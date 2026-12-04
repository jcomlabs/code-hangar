//! Test-only SQLCipher aggregate transaction evidence. No scanner or real file
//! bodies are read: ScannedFile values describe explicitly synthetic DB inputs.
//! Commit hooks count accepted commit callbacks, not fsyncs or storage writes.

use super::*;
use rusqlite::hooks::Action;
use std::sync::atomic::AtomicUsize;

#[path = "../../../scripts/qa-scan-benchmark-files.rs"]
mod owned_files;
use owned_files::OwnedDirectory;

const QA_NAV_BASE: i64 = 1_024_000;
const ORIGINAL_WORD: &str = "qaaggregateoriginal";
const CHANGED_WORD: &str = "qaaggregatechanged";

struct Fixture {
    db: Option<Db>,
    owner: Option<OwnedDirectory>,
    project_id: i64,
    context: usize,
    opaque: usize,
}

impl Fixture {
    fn create(context: usize, opaque: usize) -> Self {
        let target = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap()
            .join("target");
        // A clean checkout that builds elsewhere (CARGO_TARGET_DIR) has no target folder yet.
        std::fs::create_dir_all(&target).unwrap();
        let owner = OwnedDirectory::create(&target, "qa-aggregate-").unwrap();
        eprintln!("aggregate-qa owner: {}", owner.path.display());
        Self {
            db: None,
            owner: Some(owner),
            project_id: 0,
            context,
            opaque,
        }
    }

    fn initialize(&mut self, checkpoint_ids: bool) {
        let owner = self.owner.as_ref().unwrap();
        eprintln!(
            "AGGREGATE_OWNER_PROOF {}",
            owner.ownership_evidence().unwrap()
        );
        self.db = Some(Db::open(owner.path.join("inventory.sqlite3")).unwrap());
        let root = owner.path.join("virtual-project");
        fs::create_dir(&root).unwrap();
        self.db().roots_add(root.to_str().unwrap()).unwrap();
        self.project_id = self
            .db()
            .project_id_for_root_path(root.to_str().unwrap())
            .unwrap()
            .unwrap();
        self.seed(checkpoint_ids);
    }

    fn db(&self) -> &Db {
        self.db.as_ref().unwrap()
    }

    fn seed(&self, checkpoint_ids: bool) {
        let conn = self.db().conn.lock().unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        let mut files = vec![
            ("docs".to_string(), true, 4_096_u64),
            ("data".to_string(), true, 8_192_u64),
        ];
        files.extend((0..self.context).map(|i| (format!("docs/doc-{i:04}.md"), false, 0)));
        files.extend((0..self.opaque).map(|i| (format!("data/item-{i:04}.dat"), false, 512)));
        let id_for = |index: usize| QA_NAV_BASE + index as i64 * 1_024 + i64::from(!checkpoint_ids);
        for (index, (relative, directory, metadata_size)) in files.iter().enumerate() {
            let context = relative.ends_with(".md");
            let body = context.then(|| format!("# Synthetic {index}\n\n{ORIGINAL_WORD}\n"));
            let size = body
                .as_ref()
                .map_or(*metadata_size, |text| text.len() as u64);
            let file = ScannedFile {
                absolute_path: format!("fixture://aggregate-qa/{relative}"),
                relative_path: relative.clone(),
                display_path: relative.clone(),
                display_name: display_name_for_path(relative),
                item_kind: if *directory { "directory" } else { "file" }.into(),
                is_markdown: context,
                is_context: context,
                is_sensitive: false,
                protected_level: None,
                child_count: 0,
                fully_scanned: true,
                collapse_default: false,
                scan_error: None,
                identity: Some(FileIdentity {
                    size_apparent: Some(size),
                    size_allocated: Some(size),
                    modified_at: Some("1000000000".into()),
                    readonly: false,
                    is_symlink: false,
                    is_reparse: false,
                    reparse_kind: None,
                    volume_id: Some("synthetic-volume".into()),
                    inode_key: Some(format!("synthetic-{index}")),
                    link_count: Some(1),
                    inaccessible: false,
                    error: None,
                }),
                body,
                body_unchanged: false,
            };
            let node_id = upsert_item_node(&tx, &file).unwrap();
            let parent = if *directory {
                None
            } else {
                Some(id_for(usize::from(!context)))
            };
            tx.execute(
                "INSERT INTO nav_item(id,project_id,node_id,parent_nav_id,path,display_path,display_name,
                   item_kind,priority,sort_key,is_context,is_markdown,fully_scanned)
                 VALUES(?1,?2,?3,?4,?5,?5,?6,?7,10,?5,?8,?8,1)",
                params![id_for(index), self.project_id, node_id, parent, relative,
                    file.display_name, file.item_kind, bool_to_i64(context)],
            ).unwrap();
            if let Some(body) = &file.body {
                index_document(
                    &tx,
                    self.project_id,
                    node_id,
                    relative,
                    &file.display_name,
                    body,
                )
                .unwrap();
            }
        }
        recalculate_child_counts(&tx, self.project_id).unwrap();
        tx.commit().unwrap();
    }

    fn close(mut self) {
        self.db = None;
        self.owner.take().unwrap().close().unwrap();
    }
}

fn with_fixture(context: usize, opaque: usize, checkpoint_ids: bool, test: impl FnOnce(&Fixture)) {
    let mut fixture = Fixture::create(context, opaque);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fixture.initialize(checkpoint_ids);
        test(&fixture);
    }));
    fixture.close();
    if let Err(payload) = outcome {
        std::panic::resume_unwind(payload);
    }
}

#[derive(Default)]
struct Counts {
    updates: AtomicUsize,
    commits: AtomicUsize,
    rollbacks: AtomicUsize,
    interrupt_fired: AtomicBool,
}

impl Counts {
    fn json(&self) -> serde_json::Value {
        json!({"navUpdates": self.updates.load(Ordering::Relaxed),
            "commitCallbacks": self.commits.load(Ordering::Relaxed),
            "rollbackCallbacks": self.rollbacks.load(Ordering::Relaxed),
            "sqlInterruptFired": self.interrupt_fired.load(Ordering::Relaxed)})
    }
}

struct Hooks<'a> {
    conn: &'a Connection,
    counts: Arc<Counts>,
}

impl<'a> Hooks<'a> {
    fn install(
        conn: &'a Connection,
        cancel_after_update: Option<Arc<AtomicBool>>,
        interrupt: bool,
    ) -> Self {
        let counts = Arc::new(Counts::default());
        let updates = Arc::clone(&counts);
        conn.update_hook(Some(move |action, database: &str, table: &str, _row| {
            if action == Action::SQLITE_UPDATE && database == "main" && table == "nav_item" {
                updates.updates.fetch_add(1, Ordering::Relaxed);
                if let Some(cancel) = &cancel_after_update {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
        }))
        .expect("install update hook");
        let commits = Arc::clone(&counts);
        conn.commit_hook(Some(move || {
            commits.commits.fetch_add(1, Ordering::Relaxed);
            false
        }))
        .expect("install commit hook");
        let rollbacks = Arc::clone(&counts);
        conn.rollback_hook(Some(move || {
            rollbacks.rollbacks.fetch_add(1, Ordering::Relaxed);
        }))
        .expect("install rollback hook");
        if interrupt {
            let progress = Arc::clone(&counts);
            conn.progress_handler(
                1,
                Some(move || {
                    progress.updates.load(Ordering::Relaxed) >= 2
                        && !progress.interrupt_fired.swap(true, Ordering::Relaxed)
                }),
            )
            .expect("install progress handler");
        }
        Self { conn, counts }
    }
}

impl Drop for Hooks<'_> {
    fn drop(&mut self) {
        // Clearing hooks on drop is best-effort: a Drop must not panic.
        let _ = self.conn.progress_handler(0, None::<fn() -> bool>);
        let _ = self.conn.update_hook(None::<fn(Action, &str, &str, i64)>);
        let _ = self.conn.commit_hook(None::<fn() -> bool>);
        let _ = self.conn.rollback_hook(None::<fn()>);
    }
}

type AggregateRow = (i64, Option<i64>, Option<i64>, Option<i64>, i64);

fn aggregate_rows(conn: &Connection, project_id: i64) -> Vec<AggregateRow> {
    let mut statement = conn.prepare("SELECT id,aggregate_apparent_bytes,aggregate_allocated_bytes,
        aggregate_physical_bytes,aggregate_bytes_partial FROM nav_item WHERE project_id=?1 ORDER BY id").unwrap();
    statement
        .query_map([project_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

#[test]
fn legacy_cff1a68_commits_each_aggregate_update() {
    with_fixture(2, 2, false, |fixture| {
        let conn = fixture.db().conn.lock().unwrap();
        assert!(conn.is_autocommit());
        let hooks = Hooks::install(&conn, None, false);
        legacy_recalculate_cff1a68(&conn, fixture.project_id, None).unwrap();
        eprintln!("AGGREGATE_LEGACY_CAUSAL {}", hooks.counts.json());
        assert_eq!(hooks.counts.updates.load(Ordering::Relaxed), 6);
        assert_eq!(hooks.counts.commits.load(Ordering::Relaxed), 6);
        assert_eq!(hooks.counts.rollbacks.load(Ordering::Relaxed), 0);
        assert!(conn.is_autocommit());
    });
}

#[test]
fn current_aggregate_refresh_commits_once() {
    with_fixture(2, 2, false, |fixture| {
        let conn = fixture.db().conn.lock().unwrap();
        let hooks = Hooks::install(&conn, None, false);
        recalculate_nav_aggregates_interruptible_timed(&conn, fixture.project_id, None).unwrap();
        eprintln!("AGGREGATE_CURRENT_CAUSAL {}", hooks.counts.json());
        assert_eq!(hooks.counts.updates.load(Ordering::Relaxed), 6);
        assert_eq!(
            hooks.counts.commits.load(Ordering::Relaxed),
            1,
            "a refresh must commit its aggregate set once"
        );
        assert_eq!(hooks.counts.rollbacks.load(Ordering::Relaxed), 0);
        assert!(conn.is_autocommit());
    });
}

fn assert_cancel_atomic(checkpoint_ids: bool) {
    with_fixture(2, 2, checkpoint_ids, |fixture| {
        let conn = fixture.db().conn.lock().unwrap();
        let before = aggregate_rows(&conn, fixture.project_id);
        let cancel = Arc::new(AtomicBool::new(false));
        let hooks = Hooks::install(&conn, Some(Arc::clone(&cancel)), false);
        let result = recalculate_nav_aggregates_interruptible_timed(
            &conn,
            fixture.project_id,
            Some(&cancel),
        );
        eprintln!(
            "AGGREGATE_CANCEL checkpointIds={checkpoint_ids} {}",
            hooks.counts.json()
        );
        assert!(cancel.load(Ordering::Relaxed));
        assert!(
            matches!(&result, Err(DbError::FileRead(message)) if message == "Cancelled"),
            "expected the precise cancellation error, got {result:?}"
        );
        assert_eq!(
            aggregate_rows(&conn, fixture.project_id),
            before,
            "cancelled refresh must leave the preceding aggregate set intact"
        );
        assert_eq!(hooks.counts.commits.load(Ordering::Relaxed), 0);
        assert!(conn.is_autocommit());
    });
}

#[test]
fn cancel_after_update_with_noncheckpoint_ids_rolls_back_whole_refresh() {
    assert_cancel_atomic(false);
}

#[test]
fn cancel_after_update_at_existing_checkpoint_rolls_back_whole_refresh() {
    assert_cancel_atomic(true);
}

#[test]
fn sqlite_interrupt_after_second_update_rolls_back_whole_refresh() {
    with_fixture(2, 2, false, |fixture| {
        let conn = fixture.db().conn.lock().unwrap();
        let before = aggregate_rows(&conn, fixture.project_id);
        let hooks = Hooks::install(&conn, None, true);
        let result =
            recalculate_nav_aggregates_interruptible_timed(&conn, fixture.project_id, None);
        eprintln!("AGGREGATE_SQL_INTERRUPT {}", hooks.counts.json());
        assert!(
            hooks.counts.interrupt_fired.load(Ordering::Relaxed),
            "real SQLite interrupt must fire, not a timer"
        );
        assert!(
            matches!(&result,
            Err(DbError::Sqlite(rusqlite::Error::SqliteFailure(error, _)))
                if error.code == ErrorCode::OperationInterrupted),
            "expected SQLite OperationInterrupted, got {result:?}"
        );
        assert_eq!(aggregate_rows(&conn, fixture.project_id), before);
        assert_eq!(hooks.counts.commits.load(Ordering::Relaxed), 0);
        assert!(conn.is_autocommit());
    });
}

fn install_abort_trigger(conn: &Connection, project_id: i64) {
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE qa_aggregate_updates(n INTEGER NOT NULL);
             INSERT INTO qa_aggregate_updates VALUES(0);
             CREATE TEMP TRIGGER qa_aggregate_abort AFTER UPDATE ON main.nav_item
             WHEN NEW.project_id = {}
             BEGIN
               UPDATE qa_aggregate_updates SET n=n+1;
               SELECT CASE WHEN (SELECT n FROM qa_aggregate_updates)=2
                 THEN RAISE(ABORT, 'qa aggregate abort') END;
             END;",
        project_id
    ))
    .unwrap();
}

#[test]
fn sqlite_trigger_abort_after_prefix_rolls_back_whole_refresh() {
    with_fixture(2, 2, false, |fixture| {
        let conn = fixture.db().conn.lock().unwrap();
        let before = aggregate_rows(&conn, fixture.project_id);
        install_abort_trigger(&conn, fixture.project_id);
        let hooks = Hooks::install(&conn, None, false);
        let result =
            recalculate_nav_aggregates_interruptible_timed(&conn, fixture.project_id, None);
        eprintln!("AGGREGATE_TRIGGER_ABORT {}", hooks.counts.json());
        assert!(
            matches!(&result,
            Err(DbError::Sqlite(rusqlite::Error::SqliteFailure(error, Some(message))))
                if error.code == ErrorCode::ConstraintViolation
                    && error.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER
                    && message == "qa aggregate abort"),
            "expected the exact synthetic SQL trigger error, got {result:?}"
        );
        assert_eq!(hooks.counts.updates.load(Ordering::Relaxed), 2);
        assert_eq!(
            aggregate_rows(&conn, fixture.project_id),
            before,
            "RAISE(ABORT) must not preserve the already-updated prefix"
        );
        let prefix: i64 = conn
            .query_row("SELECT n FROM qa_aggregate_updates", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            prefix, 0,
            "the transaction must also roll back its trigger writes"
        );
        assert_eq!(hooks.counts.commits.load(Ordering::Relaxed), 0);
        assert!(conn.is_autocommit());
    });
}

#[test]
fn trigger_abort_inside_outer_transaction_preserves_caller_state_until_rollback() {
    with_fixture(2, 2, false, |fixture| {
        let conn = fixture.db().conn.lock().unwrap();
        let before = aggregate_rows(&conn, fixture.project_id);
        install_abort_trigger(&conn, fixture.project_id);
        conn.execute_batch(
            "CREATE TEMP TABLE qa_caller_sentinel(value TEXT NOT NULL);
             INSERT INTO qa_caller_sentinel VALUES('original');",
        )
        .unwrap();
        let outer = conn.unchecked_transaction().unwrap();
        outer
            .execute(
                "UPDATE qa_caller_sentinel SET value='pending caller write'",
                [],
            )
            .unwrap();
        let hooks = Hooks::install(&conn, None, false);
        let result =
            recalculate_nav_aggregates_interruptible_timed(&outer, fixture.project_id, None);
        assert!(
            matches!(&result,
                Err(DbError::Sqlite(rusqlite::Error::SqliteFailure(error, Some(message))))
                    if error.code == ErrorCode::ConstraintViolation
                        && error.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER
                        && message == "qa aggregate abort"),
            "expected the exact synthetic SQL trigger error, got {result:?}"
        );
        assert!(
            !conn.is_autocommit(),
            "ABORT must leave the caller's transaction active"
        );
        assert_eq!(hooks.counts.updates.load(Ordering::Relaxed), 2);
        assert_eq!(hooks.counts.commits.load(Ordering::Relaxed), 0);
        let sentinel = || {
            conn.query_row("SELECT value FROM qa_caller_sentinel", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap()
        };
        let prefix = || {
            conn.query_row("SELECT n FROM qa_aggregate_updates", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
        };
        assert_eq!(sentinel(), "pending caller write");
        assert_eq!(
            prefix(),
            1,
            "the successful prefix remains under caller ownership"
        );
        assert_eq!(
            aggregate_rows(&conn, fixture.project_id)
                .iter()
                .zip(&before)
                .filter(|(after, prior)| after != prior)
                .count(),
            1
        );
        outer.rollback().unwrap();
        assert!(conn.is_autocommit());
        assert_eq!(sentinel(), "original");
        assert_eq!(prefix(), 0);
        assert_eq!(aggregate_rows(&conn, fixture.project_id), before);
        assert_eq!(hooks.counts.commits.load(Ordering::Relaxed), 0);
    });
}

#[test]
fn refresh_inside_outer_transaction_preserves_caller_rollback() {
    with_fixture(2, 2, false, |fixture| {
        let conn = fixture.db().conn.lock().unwrap();
        let before = aggregate_rows(&conn, fixture.project_id);
        let outer = conn.unchecked_transaction().unwrap();
        let hooks = Hooks::install(&conn, None, false);
        recalculate_nav_aggregates_interruptible_timed(&outer, fixture.project_id, None).unwrap();
        assert!(
            !conn.is_autocommit(),
            "helper must not commit its caller's transaction"
        );
        assert_ne!(aggregate_rows(&conn, fixture.project_id), before);
        assert_eq!(hooks.counts.commits.load(Ordering::Relaxed), 0);
        outer.rollback().unwrap();
        assert_eq!(aggregate_rows(&conn, fixture.project_id), before);
        assert_eq!(hooks.counts.rollbacks.load(Ordering::Relaxed), 1);
    });
}

#[test]
fn refresh_inside_outer_transaction_allows_caller_commit() {
    with_fixture(2, 2, false, |fixture| {
        let conn = fixture.db().conn.lock().unwrap();
        let outer = conn.unchecked_transaction().unwrap();
        let hooks = Hooks::install(&conn, None, false);
        recalculate_nav_aggregates_interruptible_timed(&outer, fixture.project_id, None).unwrap();
        let inside = aggregate_rows(&conn, fixture.project_id);
        assert!(!conn.is_autocommit());
        assert_eq!(hooks.counts.commits.load(Ordering::Relaxed), 0);
        outer.commit().unwrap();
        assert_eq!(aggregate_rows(&conn, fixture.project_id), inside);
        assert_eq!(hooks.counts.commits.load(Ordering::Relaxed), 1);
        assert_eq!(hooks.counts.rollbacks.load(Ordering::Relaxed), 0);
    });
}

fn stable_db_snapshot(conn: &Connection, project_id: i64) -> serde_json::Value {
    let nav = load_nav_items_unordered(
        conn,
        "WHERE project_id = ?1 ORDER BY nav_item.id",
        [project_id],
    )
    .unwrap();
    let mut statement = conn
        .prepare(
            "SELECT node_id,path,title,body FROM document_fts WHERE project_id=?1 ORDER BY node_id",
        )
        .unwrap();
    let bodies = statement
        .query_map([project_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let mut statement = conn
        .prepare(
            "SELECT n.id,n.path,n.size_apparent,n.size_allocated,n.mtime,n.attributes
        FROM node n JOIN nav_item ni ON ni.node_id=n.id WHERE ni.project_id=?1 ORDER BY n.id",
        )
        .unwrap();
    let nodes = statement
        .query_map([project_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    json!({"nav": nav, "ftsBodies": bodies, "nodeMetadata": nodes})
}

fn change_twenty_four(fixture: &Fixture) {
    let conn = fixture.db().conn.lock().unwrap();
    let tx = conn.unchecked_transaction().unwrap();
    for prefix in ["docs/doc", "data/item"] {
        for index in 0..12 {
            let relative = format!(
                "{prefix}-{index:04}.{}",
                if prefix.starts_with("docs") {
                    "md"
                } else {
                    "dat"
                }
            );
            let node_id: i64 = tx
                .query_row(
                    "SELECT node_id FROM nav_item WHERE project_id=?1 AND path=?2",
                    params![fixture.project_id, relative],
                    |row| row.get(0),
                )
                .unwrap();
            tx.execute("UPDATE node SET size_apparent=size_apparent+64,size_allocated=size_allocated+64,mtime='2000000000' WHERE id=?1", [node_id]).unwrap();
            if prefix.starts_with("docs") {
                let body = format!("# Changed {index}\n\n{ORIGINAL_WORD}\n{CHANGED_WORD}\n");
                delete_document_membership(&tx, fixture.project_id, node_id).unwrap();
                index_document(
                    &tx,
                    fixture.project_id,
                    node_id,
                    &relative,
                    &relative,
                    &body,
                )
                .unwrap();
                tx.execute("UPDATE node SET attributes=json_set(attributes,'$.body',?2),size_apparent=?3,size_allocated=?3 WHERE id=?1",
                    params![node_id, body, body.len() as i64]).unwrap();
            }
        }
    }
    tx.commit().unwrap();
}

fn measure(fixture: &Fixture, legacy: bool) -> (serde_json::Value, serde_json::Value) {
    let conn = fixture.db().conn.lock().unwrap();
    let hooks = Hooks::install(&conn, None, false);
    let started = Instant::now();
    let timing = if legacy {
        legacy_recalculate_cff1a68(&conn, fixture.project_id, None)
    } else {
        recalculate_nav_aggregates_interruptible_timed(&conn, fixture.project_id, None)
    }
    .unwrap();
    let elapsed_us = started.elapsed().as_micros();
    let counts = hooks.counts.json();
    assert!(conn.is_autocommit());
    assert_eq!(hooks.counts.rollbacks.load(Ordering::Relaxed), 0);
    drop(hooks);
    let snapshot = stable_db_snapshot(&conn, fixture.project_id);
    (
        json!({"variant": if legacy { "legacy-cff1a68" } else { "current" }, "elapsedUs": elapsed_us,
        "selectMs": timing.select_ms, "computeMs": timing.compute_ms, "updateMs": timing.update_ms,
        "hooks": counts}),
        snapshot,
    )
}

#[test]
#[ignore = "Explicit serial SQLCipher-only A/B; no filesystem/API/cold-cache claim"]
fn aggregate_sqlcipher_ab_first_unchanged_and_twenty_four_changes() {
    let mut records = Vec::new();
    for repetition in 0..3 {
        with_fixture(240, 2160, false, |baseline| {
            with_fixture(240, 2160, false, |candidate| {
                assert_eq!(baseline.context + baseline.opaque + 2, 2_402);
                let mut preceding_snapshot: Option<serde_json::Value> = None;
                for phase in ["first-update", "unchanged", "24-changes"] {
                    if phase == "24-changes" {
                        change_twenty_four(baseline);
                        change_twenty_four(candidate);
                    }
                    let (a, b) = if repetition % 2 == 0 {
                        (measure(baseline, true), measure(candidate, false))
                    } else {
                        let b = measure(candidate, false);
                        let a = measure(baseline, true);
                        (a, b)
                    };
                    assert_eq!(a.1, b.1, "A/B semantic mismatch in {phase}");
                    if phase == "unchanged" {
                        assert_eq!(
                            preceding_snapshot.as_ref().unwrap(),
                            &a.1,
                            "Unchanged pass changed semantic data"
                        );
                    } else if phase == "24-changes" {
                        let before = preceding_snapshot.as_ref().unwrap();
                        let differing_rows = |field: &str| {
                            before[field]
                                .as_array()
                                .unwrap()
                                .iter()
                                .zip(a.1[field].as_array().unwrap())
                                .filter(|(left, right)| left != right)
                                .count()
                        };
                        assert_eq!(
                            differing_rows("nodeMetadata"),
                            24,
                            "Exactly24 synthetic file records must change"
                        );
                        assert_eq!(
                            differing_rows("ftsBodies"),
                            12,
                            "Only the12 Markdown bodies must change"
                        );
                    }
                    preceding_snapshot = Some(a.1.clone());
                    let digest = blake3::hash(&serde_json::to_vec(&a.1).unwrap())
                        .to_hex()
                        .to_string();
                    records.push(json!({"phase": phase, "repetition": repetition, "baselineFirst": repetition % 2 == 0,
                        "baseline": a.0, "candidate": b.0, "equivalent": true, "snapshotBlake3": digest}));
                }
                for fixture in [baseline, candidate] {
                    let database = fixture
                        .owner
                        .as_ref()
                        .unwrap()
                        .path
                        .join("inventory.sqlite3");
                    // Original connection remains open: this is a second keyed
                    // connection check, not a close/reopen or cold-start proof.
                    let second_db = Db::open(database).unwrap();
                    let first =
                        stable_db_snapshot(&fixture.db().conn.lock().unwrap(), fixture.project_id);
                    let second =
                        stable_db_snapshot(&second_db.conn.lock().unwrap(), fixture.project_id);
                    assert_eq!(
                        first, second,
                        "Second SQLCipher connection changed semantic data"
                    );
                }
            });
        });
    }
    println!(
        "AGGREGATE_SQLCIPHER_AB {}",
        json!({"schemaVersion": 1,
        "kind": "synthetic-sqlcipher-aggregate-only-ab", "baselineCommit": "cff1a68",
        "rowsPerProject": 2402, "changedFiles": 24, "records": records, "cleanup": "verified-removed",
        "secondKeyedConnectionVerified": true,
        "boundary": "Only the aggregate function over synthetic DB rows. Three paired observations per phase, not a robust distribution or cold-cache result. No scanner, API, UI, CPU/peak RAM or raw encrypted-file byte equivalence. Commit hooks count callbacks, not fsyncs. A second SQLCipher connection checks semantic rows, FTS and stored body bytes while the original remains open; no close/reopen claim."})
    );
}

// The baseline below is the complete aggregate function from clean cff1a68,
// renamed only. It shares that version's unchanged accounting helpers, not a
// copied scanner/database. The original normalized-source hash is recorded below.
// SHA-256 (UTF-8 LF, original name): 50516327123C8BFA3A7F7B5D8B993D70CC8E7BA0B2E40371A827F5F6494E2E35
fn legacy_recalculate_cff1a68(
    conn: &Connection,
    project_id: i64,
    cancel: Option<&AtomicBool>,
) -> DbResult<NavAggregateTiming> {
    check_cancelled(cancel)?;
    let select_started = Instant::now();
    let mut stmt = conn.prepare(
        "SELECT ni.id, ni.parent_nav_id, ni.node_id, ni.fully_scanned, ni.scan_error,
                n.size_apparent, n.size_allocated, n.volume_id, n.inode_key
         FROM nav_item ni
         LEFT JOIN node n ON n.id = ni.node_id
         WHERE ni.project_id = ?1",
    )?;
    let rows = stmt.query_map(params![project_id], |row| {
        let id = row.get::<_, i64>(0)?;
        let parent_nav_id = row.get::<_, Option<i64>>(1)?;
        let fully_scanned = row.get::<_, i64>(3)? == 1;
        let scan_error = row.get::<_, Option<String>>(4)?;
        Ok((
            id,
            AggregateSource {
                node_id: row.get(2)?,
                parent_nav_id,
                size_apparent: row.get::<_, Option<i64>>(5)?.unwrap_or_default().max(0) as u64,
                size_allocated: row
                    .get::<_, Option<i64>>(6)?
                    .map(|value| value.max(0) as u64),
                volume_id: row.get(7)?,
                inode_key: row.get(8)?,
                partial: !fully_scanned || scan_error.is_some(),
            },
        ))
    })?;
    let mut sources = Vec::new();
    for row in rows {
        if sources.len() % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        sources.push(row?);
    }
    let select_ms = elapsed_ms(select_started);

    let compute_started = Instant::now();
    let mut records = HashMap::new();
    let mut children_by_parent: HashMap<Option<i64>, Vec<i64>> = HashMap::new();
    for (id, source) in sources {
        if records.len() % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        children_by_parent
            .entry(source.parent_nav_id)
            .or_default()
            .push(id);
        records.insert(id, source);
    }

    let mut visited = HashSet::new();
    let mut visiting = HashSet::new();
    let mut results = HashMap::new();
    for id in children_by_parent.get(&None).cloned().unwrap_or_default() {
        check_cancelled(cancel)?;
        accumulate_nav_aggregate(
            id,
            &records,
            &children_by_parent,
            &mut results,
            &mut visited,
            &mut visiting,
        );
    }
    for id in records.keys().copied().collect::<Vec<_>>() {
        if !visited.contains(&id) {
            check_cancelled(cancel)?;
            accumulate_nav_aggregate(
                id,
                &records,
                &children_by_parent,
                &mut results,
                &mut visited,
                &mut visiting,
            );
        }
    }
    let compute_ms = elapsed_ms(compute_started);

    let update_started = Instant::now();
    let mut update = conn.prepare(
        "UPDATE nav_item
         SET aggregate_apparent_bytes = ?2,
             aggregate_allocated_bytes = ?3,
             aggregate_physical_bytes = ?4,
             aggregate_bytes_partial = ?5
         WHERE id = ?1",
    )?;
    for (id, aggregate) in results {
        if id % 1024 == 0 {
            check_cancelled(cancel)?;
        }
        update.execute(params![
            id,
            u64_to_i64(aggregate.apparent_bytes),
            aggregate.allocated_bytes.map(u64_to_i64),
            u64_to_i64(aggregate.physical_bytes),
            bool_to_i64(aggregate.partial)
        ])?;
    }
    let update_ms = elapsed_ms(update_started);

    Ok(NavAggregateTiming {
        select_ms,
        compute_ms,
        update_ms,
    })
}
