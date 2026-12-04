//! Opt-in Windows QA of the real API -> JobStore -> SQLCipher scan lifecycle.
//!
//! No application-profile redirection, discovery, fixture-loaded fake scan, or
//! policy overrides. The only registered root and every runtime output belong
//! to this test's newly created directory. Run this ignored test explicitly and
//! serially, with the build lane clear; its timings are not an API A/B benchmark.

use super::{roots_add, roots_list, scan_cancel, scan_start, scan_status, AppState};
use hangar_core::{NavItem, ScanStatus};
use hangar_db::{Db, DocumentSearchOptions};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, TryLockError};
use std::time::{Duration, Instant};

// Reuse the reviewed create-new/identity/reparse/cleanup boundary. Its three
// tests use only their own TempDirs; the NTFS junction helper uses NO_WINDOW.
#[path = "../../../scripts/qa-scan-benchmark-files.rs"]
mod owned_files;
use owned_files::OwnedDirectory;

const CONTEXT_FILES: usize = 240;
const OPAQUE_FILES: usize = 2_160;
const CHANGED_PER_KIND: usize = 12;
const POLL: Duration = Duration::from_millis(10);
const SCAN_TIMEOUT: Duration = Duration::from_secs(180);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(60);
const ORIGINAL_WORD: &str = "qainitialcontext";
const CHANGED_WORD: &str = "qachangedcontext";
const OPAQUE_WORD: &str = "qaopaquebody";

fn require(condition: bool, message: impl Into<String>) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1_000.0
}

fn terminal(status: &ScanStatus) -> bool {
    matches!(
        status.state.as_str(),
        "completed" | "cancelled" | "partial" | "failed"
    )
}

/// JobStore is a last-value snapshot, not an event stream. All observations
/// retain that distinction; an unobserved intermediate phase/progress is null.
fn observe_scan(state: &AppState, id: &str, started: Instant) -> Result<Value, String> {
    let mut samples = Vec::new();
    let mut last_signature = None;
    let mut last_update_observed = 0.0_f64;
    let mut last_poll = 0.0_f64;
    let mut max_poll_gap = 0.0_f64;
    let mut max_observed_update_silence = 0.0_f64;
    let mut first_nonterminal_progress = None;
    let mut first_phase = json!({
        "estimating": null, "preparing": null, "scanning": null,
        "persisting": null, "finalizing": null,
    });
    loop {
        let status = scan_status(state, id.to_string())?;
        let observed_ms = ms(started);
        max_poll_gap = max_poll_gap.max(observed_ms - last_poll);
        last_poll = observed_ms;
        if first_phase
            .get(&status.scan_phase)
            .is_some_and(Value::is_null)
        {
            first_phase[&status.scan_phase] = json!(observed_ms);
        }
        let signature = (
            status.state.clone(),
            status.scan_phase.clone(),
            status.updated_at_ms,
            status.scanned_files,
            status.indexed_documents,
        );
        if last_signature.as_ref() != Some(&signature) {
            max_observed_update_silence =
                max_observed_update_silence.max(observed_ms - last_update_observed);
            last_update_observed = observed_ms;
            samples.push(json!({
                "observedMs": observed_ms, "state": status.state,
                "phase": status.scan_phase, "updatedAtMs": status.updated_at_ms,
                "scannedFiles": status.scanned_files,
                "indexedDocuments": status.indexed_documents,
            }));
            last_signature = Some(signature);
        }
        if !terminal(&status) && status.scanned_files > 0 && first_nonterminal_progress.is_none() {
            first_nonterminal_progress = Some(observed_ms);
        }
        if terminal(&status) {
            require(
                status.state == "completed" && !status.partial && status.error.is_none(),
                format!(
                    "Scan did not complete: {} / {:?}",
                    status.state, status.error
                ),
            )?;
            require(
                status.scan_ms.is_some()
                    && status.persist_ms.is_some()
                    && status.finalize_ms.is_some(),
                "Missing native scan/persist/finalize timings",
            )?;
            return Ok(json!({
                "apiToObservedTerminalMs": observed_ms,
                "firstObservedNonterminalProgressMs": first_nonterminal_progress,
                "firstObservedPhaseMs": first_phase,
                "maxObservedUpdateSilenceMs": max_observed_update_silence,
                "maxPollingGapMs": max_poll_gap, "pollIntervalMs": POLL.as_millis(),
                "samples": samples, "terminal": status,
                "boundary": "Polling snapshots can miss transitions. scanMs includes persistMs; accounting timings are within finalizeMs. Missing timings are null, not zero. No UI/IPC/event-delivery timing.",
            }));
        }
        require(
            started.elapsed() < SCAN_TIMEOUT,
            "Scan observation deadline exceeded",
        )?;
        std::thread::sleep(POLL);
    }
}

/// The worker publishes terminal status before leaving its scope. Obtaining
/// the write side proves its read-side scan/finalization scope has drained.
fn drain_scan_scope(state: &AppState) -> Result<f64, String> {
    let started = Instant::now();
    loop {
        match state.inventory_mutation_gate.try_write() {
            Ok(guard) => {
                drop(guard);
                let drained = ms(started);
                // The scan thread itself, not only its lock, has ended.
                require(
                    state.wait_for_background_work(DRAIN_TIMEOUT) == 0,
                    "Scan thread did not end; fixture must be retained",
                )?;
                return Ok(drained);
            }
            Err(TryLockError::Poisoned(_)) => return Err("Scan coordination lock poisoned".into()),
            Err(TryLockError::WouldBlock) => {}
        }
        require(
            started.elapsed() < DRAIN_TIMEOUT,
            "Scan scope did not drain; fixture must be retained",
        )?;
        std::thread::sleep(POLL);
    }
}

fn flatten(items: &[NavItem], output: &mut BTreeMap<String, NavItem>) -> Result<(), String> {
    for item in items {
        require(
            !item.path.starts_with("fixture://") && !item.path.contains(".."),
            "Unexpected navigation path outside the synthetic project",
        )?;
        require(
            item.fully_scanned && !item.aggregate_bytes_partial && item.scan_error.is_none(),
            format!("Incomplete navigation item: {}", item.path),
        )?;
        let mut item_without_children = item.clone();
        item_without_children.children.clear();
        require(
            output
                .insert(item.path.clone(), item_without_children)
                .is_none(),
            "Duplicate navigation path",
        )?;
        flatten(&item.children, output)?;
    }
    Ok(())
}

fn search_paths(db: &Db, project_id: i64, word: &str) -> Result<Vec<String>, String> {
    let result = db
        .search_documents_filtered(DocumentSearchOptions {
            query: word,
            project_id: Some(project_id),
            indexed_kind: None,
            path_filter: None,
            name_filter: None,
            include_fixture_projects: false,
            limit: 500,
        })
        .map_err(|error| error.to_string())?;
    require(
        !result.truncated,
        "Synthetic FTS verification was truncated",
    )?;
    require(
        result.hits.iter().all(|hit| hit.project_id == project_id),
        "FTS result escaped its requested project",
    )?;
    let mut paths: Vec<_> = result.hits.into_iter().map(|hit| hit.path).collect();
    paths.sort();
    Ok(paths)
}

struct Fixture {
    // No implicit recursive Drop. Errors/panics also pass through verified
    // quiescence + cleanup; a failed proof retains the exact owner directory.
    owned: Option<OwnedDirectory>,
    state: Option<AppState>,
    active_job: Option<String>,
    files: BTreeMap<String, Vec<u8>>,
    changed_paths: Vec<String>,
    root_id: i64,
    project_id: i64,
}

impl Fixture {
    fn owner(&self) -> &OwnedDirectory {
        self.owned.as_ref().expect("fixture owner is live")
    }

    fn project_path(&self) -> PathBuf {
        self.owner().path.join("project")
    }

    fn database_path(&self) -> PathBuf {
        self.owner().path.join("inventory").join("scan.sqlite3")
    }

    fn state(&self) -> &AppState {
        self.state.as_ref().expect("fixture state is open")
    }

    fn generate(&mut self) -> Result<(), String> {
        for index in 0..CONTEXT_FILES {
            let source = format!(
                "# QA document {index}\n\n{ORIGINAL_WORD}\n\n[Local](doc-0000.md)\n\n{}",
                "synthetic context\n".repeat(100)
            );
            self.files
                .insert(format!("docs/doc-{index:04}.md"), source.into_bytes());
        }
        for index in 0..OPAQUE_FILES {
            self.files.insert(
                format!("data/item-{index:04}.dat"),
                format!(
                    "{OPAQUE_WORD} {index}\n{}",
                    "metadata-only payload\n".repeat(24)
                )
                .into_bytes(),
            );
        }
        for (relative, bytes) in &self.files {
            let path = self.project_path().join(relative);
            self.owner().ensure_parent(&path)?;
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|error| error.to_string())?;
            file.write_all(bytes).map_err(|error| error.to_string())?;
        }
        self.owner().ensure_parent(&self.database_path())?;
        Ok(())
    }

    fn open(&mut self) -> Result<Value, String> {
        let started = Instant::now();
        self.state = Some(AppState::open(self.database_path())?);
        loop {
            let status = self.state().startup_status();
            if status.state == "failed" {
                return Err(format!(
                    "Native encrypted inventory failed: {}",
                    status.message
                ));
            }
            if status.state == "ready" {
                require(
                    roots_list(self.state())?.is_empty(),
                    "Fresh DB unexpectedly has scan roots",
                )?;
                return Ok(json!({"apiToObservedReadyMs": ms(started), "native": status}));
            }
            require(
                started.elapsed() < DRAIN_TIMEOUT,
                "Inventory startup deadline exceeded",
            )?;
            std::thread::sleep(POLL);
        }
    }

    fn register(&mut self) -> Result<(), String> {
        let root = roots_add(
            self.state(),
            self.project_path().to_string_lossy().into_owned(),
        )?;
        self.root_id = root.id;
        let db = self.state().db()?;
        let targets = db
            .scan_targets_for_ids(&[root.id])
            .map_err(|error| error.to_string())?;
        require(
            targets.len() == 1,
            "Expected one explicit synthetic scan target",
        )?;
        require(
            fs::canonicalize(&targets[0].raw_path).map_err(|error| error.to_string())?
                == fs::canonicalize(self.project_path()).map_err(|error| error.to_string())?,
            "Registered target differs from the owned synthetic root",
        )?;
        self.project_id = db
            .project_id_for_root_path(&targets[0].raw_path)
            .map_err(|error| error.to_string())?
            .ok_or("Synthetic project was not registered")?;
        require(
            roots_list(self.state())?.len() == 1,
            "Scan root catalogue is not isolated",
        )
    }

    fn scan(&mut self, phase: &str) -> Result<Value, String> {
        self.owner().validate()?;
        let started = Instant::now();
        let id = scan_start(
            self.state(),
            Some(vec![self.root_id]),
            Some("balanced".into()),
        )?;
        self.active_job = Some(id.clone());
        let mut report = observe_scan(self.state(), &id, started)?;
        report["scanScopeDrainMs"] = json!(drain_scan_scope(self.state())?);
        self.active_job = None;
        require(
            report["terminal"]["rootIds"] == json!([self.root_id]),
            "Job scanned unexpected roots",
        )?;
        require(
            report["terminal"]["scannedFiles"] == json!(self.files.len() + 2),
            "Unexpected inventory count",
        )?;
        require(
            report["terminal"]["indexedDocuments"] == json!(CONTEXT_FILES),
            "Unexpected body indexing count",
        )?;
        require(
            report["terminal"]["bodyReadMs"].is_null(),
            "Unexpected unreviewed timing instrumentation",
        )?;
        require(
            report["terminal"]["estimateMs"].is_null() == (phase != "initial"),
            "Initial/previous-inventory estimate path differed from the intended scenario",
        )?;
        report["phase"] = json!(phase);
        eprintln!("native-scan-lifecycle {phase}: terminal and scope drain verified");
        Ok(report)
    }

    fn verify(&self, db: &Db) -> Result<(Value, BTreeMap<String, NavItem>), String> {
        let roots = db.roots_list().map_err(|error| error.to_string())?;
        require(
            roots.len() == 1 && roots[0].id == self.root_id && roots[0].last_scanned_at.is_some(),
            "Encrypted DB did not persist a complete scan",
        )?;
        let project = db
            .project_get(self.project_id)
            .map_err(|error| error.to_string())?
            .ok_or("Synthetic project disappeared")?;
        require(
            project.scan_state == "scanned" && project.source == "scan",
            "Project is not fully finalized",
        )?;
        let mut navigation = BTreeMap::new();
        flatten(
            &db.project_nav_tree(self.project_id)
                .map_err(|error| error.to_string())?,
            &mut navigation,
        )?;
        require(
            navigation.len() == self.files.len() + 2,
            "Final navigation count differs from fixture",
        )?;
        for (relative, bytes) in &self.files {
            let item = navigation
                .get(relative)
                .ok_or_else(|| format!("Missing persisted path: {relative}"))?;
            require(
                item.item_kind == "file"
                    && item.node_id.is_some()
                    && item.aggregate_apparent_bytes == Some(bytes.len() as u64),
                format!("Incorrect persisted file metadata: {relative}"),
            )?;
        }
        for directory in ["docs", "data"] {
            let expected_bytes: u64 = self
                .files
                .iter()
                .filter(|(path, _)| path.starts_with(&format!("{directory}/")))
                .map(|(_, bytes)| bytes.len() as u64)
                .sum();
            let item = navigation
                .get(directory)
                .ok_or("Missing finalized directory")?;
            // The native aggregate contract includes the directory node's own
            // apparent bytes as well as descendants (FootprintAccumulator).
            // Do not assume every Windows directory reports a zero size.
            let own_bytes = hangar_fs::inspect_path_identity(&self.project_path().join(directory))
                .size_apparent
                .ok_or("Cannot verify owned directory metadata")?;
            let expected_total = expected_bytes.saturating_add(own_bytes);
            let expected_children = if directory == "docs" {
                CONTEXT_FILES
            } else {
                OPAQUE_FILES
            };
            require(
                item.aggregate_apparent_bytes == Some(expected_total)
                    && item.child_count == expected_children as i64,
                format!(
                    "Directory {directory}: aggregate {:?}, expected {expected_total} \
                     (files {expected_bytes}, own {own_bytes}); children {}, expected {expected_children}",
                    item.aggregate_apparent_bytes, item.child_count
                ),
            )?;
        }
        let original = search_paths(db, self.project_id, ORIGINAL_WORD)?;
        let changed = search_paths(db, self.project_id, CHANGED_WORD)?;
        let expected_context: Vec<_> = self
            .files
            .keys()
            .filter(|path| path.starts_with("docs/"))
            .cloned()
            .collect();
        let expected_changed: Vec<_> = self
            .changed_paths
            .iter()
            .filter(|path| path.starts_with("docs/"))
            .cloned()
            .collect();
        require(
            original == expected_context && changed == expected_changed,
            "Persisted FTS does not match the exact synthetic edits",
        )?;
        require(
            search_paths(db, self.project_id, OPAQUE_WORD)?.is_empty(),
            "Opaque file bodies entered the index",
        )?;
        // Deliberately use the DB-only API: hangar-api's corresponding wrapper
        // enriches events using installed-application/profile information.
        let events = db
            .recent_file_changes(Some(self.project_id), 200)
            .map_err(|error| error.to_string())?;
        let mut event_paths: Vec<_> = events.iter().map(|event| event.path.clone()).collect();
        event_paths.sort();
        require(
            event_paths == self.changed_paths
                && events.iter().all(|event| event.change_kind == "modified"),
            "Completed scan timeline differs from the exact synthetic changes",
        )?;
        let encoded = serde_json::to_vec(&navigation).map_err(|error| error.to_string())?;
        Ok((
            json!({
                "navigationItems": navigation.len(), "contextHits": original.len(),
                "changedContextHits": changed.len(), "opaqueBodyHits": 0,
                "fileChangeEvents": events.len(), "navigationBlake3": blake3::hash(&encoded).to_hex().to_string(),
                "lastScannedAt": roots[0].last_scanned_at, "projectScanState": project.scan_state,
            }),
            navigation,
        ))
    }

    fn change_one_percent(&mut self) -> Result<(), String> {
        let mut changed: Vec<_> = self
            .files
            .keys()
            .filter(|path| path.starts_with("docs/"))
            .take(CHANGED_PER_KIND)
            .cloned()
            .collect();
        changed.extend(
            self.files
                .keys()
                .filter(|path| path.starts_with("data/"))
                .take(CHANGED_PER_KIND)
                .cloned(),
        );
        changed.sort();
        require(
            changed.len() * 100 == self.files.len(),
            "Change set is not exactly one percent",
        )?;
        for relative in &changed {
            let path = self.project_path().join(relative);
            self.owner().ensure_parent(&path)?;
            hangar_fs::validate_local_content_path(&path).map_err(|error| error.to_string())?;
            let expected = self
                .files
                .get(relative)
                .ok_or("Missing synthetic manifest entry")?;
            require(
                fs::read(&path).map_err(|error| error.to_string())? == *expected,
                "Synthetic source changed before its authorized edit",
            )?;
            let extra = format!("\n{CHANGED_WORD}: deliberate one-percent size-changing edit.\n");
            let mut file = OpenOptions::new()
                .append(true)
                .open(&path)
                .map_err(|error| error.to_string())?;
            file.write_all(extra.as_bytes())
                .map_err(|error| error.to_string())?;
            self.files
                .get_mut(relative)
                .expect("manifest entry exists")
                .extend_from_slice(extra.as_bytes());
        }
        self.changed_paths = changed;
        Ok(())
    }

    fn run(&mut self) -> Result<Value, String> {
        let setup_started = Instant::now();
        self.generate()?;
        let generation_ms = ms(setup_started);
        let startup = self.open()?;
        self.register()?;
        let mut initial = self.scan("initial")?;
        let (initial_verification, initial_nav) = self.verify(&self.state().db()?)?;
        initial["verification"] = initial_verification;
        let mut unchanged = self.scan("unchanged")?;
        let (unchanged_verification, unchanged_nav) = self.verify(&self.state().db()?)?;
        require(
            initial_nav == unchanged_nav,
            "No-edit rescan changed persisted navigation identity or data",
        )?;
        unchanged["verification"] = unchanged_verification;
        self.change_one_percent()?;
        let mut changed = self.scan("changed-one-percent")?;
        let (changed_verification, changed_nav) = self.verify(&self.state().db()?)?;
        for (path, item) in &initial_nav {
            let current = changed_nav
                .get(path)
                .ok_or("One-percent edit removed navigation")?;
            require(
                item.id == current.id && item.node_id == current.node_id,
                "In-place edit replaced stable navigation/node identity",
            )?;
        }
        changed["verification"] = changed_verification;
        self.quiesce()?;
        self.state = None;
        let database = self.database_path();
        let mut header = Vec::new();
        fs::File::open(&database)
            .map_err(|error| error.to_string())?
            .take(16)
            .read_to_end(&mut header)
            .map_err(|error| error.to_string())?;
        require(
            header.len() == 16 && header != b"SQLite format 3\0",
            "File is not an encrypted SQLite inventory",
        )?;
        require(
            fs::metadata(database.with_file_name("scan.sqlite3.key.dpapi"))
                .map_err(|error| error.to_string())?
                .len()
                > 0,
            "Native DPAPI key sidecar is missing",
        )?;
        let reopen_started = Instant::now();
        let reopened = Db::open(&database).map_err(|error| error.to_string())?;
        let reopen_ms = ms(reopen_started);
        let (reopened_verification, reopened_nav) = self.verify(&reopened)?;
        require(
            reopened_nav == changed_nav,
            "Encrypted reopen changed persisted navigation",
        )?;
        drop(reopened);
        Ok(json!({
            "schemaVersion": 1, "kind": "synthetic-native-api-scan-lifecycle", "nativeExecution": "passed",
            "syntheticInputs": true, "mode": "balanced", "payloadFiles": self.files.len(),
            "contextFiles": CONTEXT_FILES, "opaqueFiles": OPAQUE_FILES,
            "changedFiles": self.changed_paths.len(), "fixtureGenerationMs": generation_ms,
            "startup": startup, "runs": [initial, unchanged, changed],
            "encryptedReopenMs": reopen_ms, "reopenedVerification": reopened_verification,
            "sourceBlake3": {
                "api": blake3::hash(include_bytes!("lib.rs")).to_hex().to_string(),
                "db": blake3::hash(include_bytes!("../../hangar-db/src/lib.rs")).to_hex().to_string(),
                "jobs": blake3::hash(include_bytes!("../../hangar-jobs/src/lib.rs")).to_hex().to_string(),
                "fs": blake3::hash(include_bytes!("../../hangar-fs/src/lib.rs")).to_hex().to_string(),
                "performance": blake3::hash(include_bytes!("performance.rs")).to_hex().to_string(),
                "harness": blake3::hash(include_bytes!("native_scan_lifecycle.rs")).to_hex().to_string(),
            },
            "boundary": "Three current-source runs, not an A/B speedup or cold-cache benchmark. Real scan_start/status and encrypted file-backed DB through finalization/reopen. Snapshot polling only; no IPC, WebView, UI paint, installed-app acceptance, CPU, peak RAM or cancellation-latency claim. Fresh DB seeds remain synthetic and all verification is scoped to the sole real registered synthetic project.",
        }))
    }

    fn quiesce(&mut self) -> Result<(), String> {
        let Some(state) = self.state.as_ref() else {
            return Ok(());
        };
        // Also wait for the startup thread's private DbSlot owner to be dropped.
        let started = Instant::now();
        while Arc::strong_count(&state.db) != 1 {
            require(
                started.elapsed() < DRAIN_TIMEOUT,
                "Startup owner did not drain; retaining fixture",
            )?;
            std::thread::sleep(POLL);
        }
        if let Some(id) = &self.active_job {
            let status = scan_status(state, id.clone())?;
            if !terminal(&status) {
                scan_cancel(state, id.clone())?;
            }
            let started = Instant::now();
            while !terminal(&scan_status(state, id.clone())?) {
                require(
                    started.elapsed() < DRAIN_TIMEOUT,
                    "Active job did not stop; retaining fixture",
                )?;
                std::thread::sleep(POLL);
            }
        }
        require(
            !state.jobs.has_any_running_job(),
            "Unexpected live scan still owns the fixture",
        )?;
        drain_scan_scope(state)?;
        self.active_job = None;
        Ok(())
    }

    fn close(&mut self) -> Result<(), String> {
        self.quiesce()?;
        self.state = None;
        self.owned.take().expect("fixture owner is live").close()
    }
}

#[test]
#[ignore = "Explicit isolated Windows API/SQLCipher QA; run serially with the build lane clear"]
fn actual_scan_start_finalizes_encrypted_inventory_initial_unchanged_and_one_percent_changed() {
    // Resolve the crate's known lexical parents without introducing `..` into
    // a runtime path: the unchanged native local-path policy refuses those.
    let parent = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("hangar-api is an immediate workspace crate")
        .join("target");
    let owned = OwnedDirectory::create(&parent, "qa-native-scan-").expect("new validated QA owner");
    let owned_path = owned.path.clone();
    let ownership = owned
        .ownership_evidence()
        .expect("captured native ownership proof");
    eprintln!("native-scan-lifecycle setup: {}", owned_path.display());
    let mut fixture = Fixture {
        owned: Some(owned),
        state: None,
        active_job: None,
        files: BTreeMap::new(),
        changed_paths: Vec::new(),
        root_id: 0,
        project_id: 0,
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fixture.run()));
    let cleanup = fixture.close();
    let mut report = match (outcome, cleanup) {
        (Ok(Ok(report)), Ok(())) => report,
        (result, cleanup) => panic!(
            "Native scan QA did not pass: {result:?}; cleanup: {cleanup:?}; exact owner: {}",
            owned_path.display()
        ),
    };
    report["ownership"] = ownership;
    report["cleanup"] = json!({"state": "verified-removed", "path": owned_path});
    // Only publish passed after native verification AND exact-owner cleanup.
    println!(
        "NATIVE_SCAN_LIFECYCLE {}",
        serde_json::to_string(&report).unwrap()
    );
}
