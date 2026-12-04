//! QA-only scanner comparison. Built only in a generated workspace, never the app.
//! Both backends receive the same self-generated local tree and identical limits.
use hangar_core::ScannedFile;
#[path = "qa-scan-benchmark-files.rs"]
mod files;
use files::OwnedDirectory;
#[path = "qa-scan-benchmark-control.rs"]
mod control;
use control::Control;
use serde_json::{json, Value};
use std::cell::Cell;
use std::fs::{self, File, FileTimes};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
enum Backend {
    Baseline,
    Candidate,
}
impl Backend {
    fn name(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Candidate => "candidate",
        }
    }
}

fn us(duration: Duration) -> u64 {
    duration.as_micros().min(u64::MAX as u128) as u64
}

#[derive(Default)]
struct Events {
    first: Option<u64>,
    last: u64,
    max_silence: u64,
    count: u64,
}
impl Events {
    fn record(&mut self, at: u64) {
        self.first.get_or_insert(at);
        self.max_silence = self.max_silence.max(at.saturating_sub(self.last));
        self.last = at;
        self.count += 1;
    }
    fn finish(&mut self, at: u64) {
        self.max_silence = self.max_silence.max(at.saturating_sub(self.last));
    }
    fn value(&self) -> Value {
        json!({"firstUs": self.first, "maxSilenceUs": self.max_silence, "events": self.count})
    }
}

fn inventory(
    backend: Backend,
    root: &Path,
    workers: usize,
    cancel_at: Option<u64>,
) -> Result<Value, String> {
    let start = Instant::now();
    let checks = Cell::new(0_u64);
    let requested = Cell::new(None::<u64>);
    let cancel = || {
        let next = checks.get() + 1;
        checks.set(next);
        if cancel_at.is_some_and(|limit| next >= limit) {
            requested.set(Some(requested.get().unwrap_or_else(|| us(start.elapsed()))));
            true
        } else {
            false
        }
    };
    let mut progress = Events::default();
    let mut batches = Events::default();
    let mut hashes: Vec<[u8; 32]> = Vec::new();
    let mut bodies = 0_u64;
    let mut body_bytes = 0_u64;
    let mut partial_items = 0_u64;
    let mut callback_us = 0_u64;
    let mut max_batch = 0_usize;
    let summary;
    {
        let on_progress = |_: u64, _: u64, _: &str| progress.record(us(start.elapsed()));
        let on_batch = |batch: Vec<ScannedFile>| -> Result<(), String> {
            let callback_start = Instant::now();
            batches.record(us(start.elapsed()));
            max_batch = max_batch.max(batch.len());
            for mut item in batch {
                if item.relative_path == ".env" && item.body.is_some() {
                    return Err("Synthetic sensitive file must remain metadata-only".into());
                }
                if item.relative_path.starts_with("node_modules/") {
                    return Err("Collapsed synthetic cache must not produce child inventory".into());
                }
                if !item.fully_scanned {
                    partial_items += 1;
                }
                // Only remove the generated absolute prefix. Identity/classification/error
                // fields stay in the digest; no body is retained beyond this callback.
                item.absolute_path = item.relative_path.clone();
                if let Some(body) = &item.body {
                    bodies += 1;
                    body_bytes += body.len() as u64;
                }
                let encoded = serde_json::to_vec(&item).map_err(|error| error.to_string())?;
                hashes.push(*blake3::hash(&encoded).as_bytes());
            }
            callback_us += us(callback_start.elapsed());
            Ok(())
        };
        macro_rules! scan {
            ($module:ident) => {{
                let limits = $module::ScanLimits { worker_count: workers, batch_size: 512, ..$module::ScanLimits::root_scan() };
                let result = $module::scan_inventory_stream(root, None, limits, None, cancel, on_progress, on_batch)?;
                json!({"scannedFiles": result.scanned_files, "indexedDocuments": result.indexed_documents,
                    "inaccessibleItems": result.inaccessible_items, "cancelled": result.cancelled,
                    "partial": result.partial, "partialError": result.partial_error, "git": result.git})
            }};
        }
        summary = match backend {
            Backend::Baseline => scan!(hangar_fs_baseline),
            Backend::Candidate => scan!(hangar_fs),
        };
    }
    let elapsed = us(start.elapsed());
    progress.finish(elapsed);
    batches.finish(elapsed);
    if cancel_at.is_some() && requested.get().is_none() {
        return Err("Synthetic cancellation checkpoint was never reached".into());
    }
    if cancel_at.is_none()
        && (summary["cancelled"] != false
            || summary["partial"] != false
            || summary["inaccessibleItems"] != 0)
    {
        return Err("Generated ordinary scan did not complete cleanly".into());
    }
    hashes.sort_unstable(); // Outside scan timing; order-independent exact item equivalence.
    let mut digest = blake3::Hasher::new();
    for hash in &hashes {
        digest.update(hash);
    }
    Ok(
        json!({"backend": backend.name(), "elapsedUs": elapsed, "digestCallbackUs": callback_us,
        "progress": progress.value(), "batches": batches.value(), "maxBatchItems": max_batch,
        "items": hashes.len(), "bodies": bodies, "bodyBytes": body_bytes, "partialItems": partial_items,
        "normalizedDigest": digest.finalize().to_hex().to_string(), "summary": summary,
        "cancellationCheckpoints": checks.get(), "cancelRequestedAtUs": requested.get(),
        "cancelReturnLatencyUs": requested.get().map(|at| elapsed.saturating_sub(at))}),
    )
}

fn estimate(backend: Backend, root: &Path, cancel_at: Option<u64>) -> Result<Value, String> {
    let start = Instant::now();
    let checks = Cell::new(0_u64);
    let requested = Cell::new(None::<u64>);
    let cancel = || {
        let next = checks.get() + 1;
        checks.set(next);
        if cancel_at.is_some_and(|limit| next >= limit) {
            requested.set(Some(requested.get().unwrap_or_else(|| us(start.elapsed()))));
            true
        } else {
            false
        }
    };
    let mut progress = Events::default();
    let on_progress = |_: u64, _: u64, _: &str| progress.record(us(start.elapsed()));
    macro_rules! run {
        ($module:ident) => {{
            let result = $module::estimate_inventory(root, None, cancel, on_progress)?;
            json!({"items": result.item_count, "apparentBytes": result.apparent_bytes,
                "inaccessibleItems": result.inaccessible_items, "cancelled": result.cancelled})
        }};
    }
    let summary = match backend {
        Backend::Baseline => run!(hangar_fs_baseline),
        Backend::Candidate => run!(hangar_fs),
    };
    let elapsed = us(start.elapsed());
    progress.finish(elapsed);
    if summary["cancelled"] != cancel_at.is_some() {
        return Err("Unexpected estimation cancellation result".into());
    }
    Ok(
        json!({"backend": backend.name(), "elapsedUs": elapsed, "progress": progress.value(),
        "summary": summary, "cancellationCheckpoints": checks.get(), "cancelRequestedAtUs": requested.get(),
        "cancelReturnLatencyUs": requested.get().map(|at| elapsed.saturating_sub(at))}),
    )
}

fn assert_pair(baseline: &Value, candidate: &Value, cancelled: bool) -> Result<(), String> {
    for field in [
        "summary",
        "items",
        "bodies",
        "bodyBytes",
        "partialItems",
        "normalizedDigest",
    ] {
        if baseline[field] != candidate[field] {
            return Err(format!("A/B semantic mismatch: {field}"));
        }
    }
    if cancelled && baseline["cancellationCheckpoints"] != candidate["cancellationCheckpoints"] {
        return Err("A/B cancellation checkpoint mismatch".into());
    }
    Ok(())
}

fn assert_stable_full_runs(records: &[Value]) -> Result<String, String> {
    let reference = &records.first().ok_or("No full scans")?["candidate"];
    for record in records {
        assert_pair(reference, &record["candidate"], false)?;
    }
    reference["normalizedDigest"]
        .as_str()
        .map(str::to_string)
        .ok_or("No full-scan digest".into())
}

fn pair(
    root: &Path,
    fixture: &str,
    phase: &str,
    workers: usize,
    index: usize,
    warmup: bool,
    estimating: bool,
    cancel_at: Option<u64>,
) -> Result<Value, String> {
    let order = if index % 2 == 0 {
        [Backend::Baseline, Backend::Candidate]
    } else {
        [Backend::Candidate, Backend::Baseline]
    };
    let run = |backend| {
        if estimating {
            estimate(backend, root, cancel_at)
        } else {
            inventory(backend, root, workers, cancel_at)
        }
    };
    let first = run(order[0])?;
    let second = run(order[1])?;
    let (baseline, candidate) = if matches!(order[0], Backend::Baseline) {
        (first, second)
    } else {
        (second, first)
    };
    assert_pair(&baseline, &candidate, cancel_at.is_some())?;
    Ok(
        json!({"fixture": fixture, "phase": phase, "workers": workers, "pair": index,
        "warmup": warmup, "order": [order[0].name(), order[1].name()], "equivalent": true,
        "baseline": baseline, "candidate": candidate}),
    )
}

struct Fixture {
    name: String,
    directory: OwnedDirectory,
    root: PathBuf,
    mutable_files: Vec<PathBuf>,
    count: usize,
    bytes: u64,
    generation_us: u64,
}
fn write_generated(path: &Path, bytes: &[u8], fixture: &mut Fixture) -> Result<(), String> {
    fixture.directory.ensure_parent(path)?;
    File::options()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|e| e.to_string())?;
    fixture.count += 1;
    fixture.bytes += bytes.len() as u64;
    Ok(())
}

fn generate(base: &Path, name: &str, smoke: bool, control: &Control) -> Result<Fixture, String> {
    control.check()?;
    let generation = Instant::now();
    let directory = OwnedDirectory::create(base, &format!("synthetic-{name}-"))?;
    let root = directory.path.clone();
    let mut fixture = Fixture {
        name: name.to_string(),
        directory,
        root: root.clone(),
        mutable_files: Vec::new(),
        count: 0,
        bytes: 0,
        generation_us: 0,
    };
    write_generated(
        &root.join("README.md"),
        b"# Synthetic scanner-only fixture\n",
        &mut fixture,
    )?;
    write_generated(
        &root.join(".env"),
        b"SYNTHETIC_ONLY=must-not-be-indexed\n",
        &mut fixture,
    )?;
    let (files, per_dir, size, prefix, extension) = match (name, smoke) {
        ("metadata", true) => (120, 20, 32, "files", "txt"),
        ("metadata", false) => (50_000, 100, 32, "files", "txt"),
        ("context", true) => (120, 20, 4096, "docs", "md"),
        ("context", false) => (5_000, 100, 4096, "docs", "md"),
        ("build-heavy", true) => (240, 40, 64, "node_modules", "js"),
        ("build-heavy", false) => (100_000, 200, 64, "node_modules", "js"),
        _ => return Err("Unknown fixed fixture".into()),
    };
    for index in 0..files {
        control.check()?;
        let path = root
            .join(prefix)
            .join(format!("shard-{:04}", index / per_dir))
            .join(format!("file-{index:06}.{extension}"));
        let mut content = vec![b'x'; size];
        if extension == "md" {
            content[..4].copy_from_slice(b"# QA");
        }
        write_generated(&path, &content, &mut fixture)?;
        fixture.mutable_files.push(path);
    }
    if name == "context" {
        for index in 0..if smoke { 2 } else { 128 } {
            control.check()?;
            let path = root.join("large").join(format!("body-{index:03}.md"));
            write_generated(
                &path,
                &vec![b'a'; if smoke { 16_384 } else { 524_288 }],
                &mut fixture,
            )?;
            fixture.mutable_files.push(path);
        }
    }
    control.check()?;
    fixture.generation_us = us(generation.elapsed());
    Ok(fixture)
}

fn change_one_percent(fixture: &Fixture, control: &Control) -> Result<usize, String> {
    let count = fixture.mutable_files.len().div_ceil(100);
    for path in fixture.mutable_files.iter().take(count) {
        control.check()?;
        fixture.directory.ensure_parent(path)?;
        hangar_fs::validate_local_content_path(path).map_err(|error| error.to_string())?;
        let before = fs::metadata(path).map_err(|e| e.to_string())?;
        let modified = before.modified().map_err(|e| e.to_string())?;
        let mut bytes = fs::read(path).map_err(|e| e.to_string())?;
        let last = bytes.last_mut().ok_or("Empty generated file")?;
        *last = if *last == b'y' { b'z' } else { b'y' };
        fs::write(path, bytes).map_err(|e| e.to_string())?;
        File::options()
            .write(true)
            .open(path)
            .and_then(|file| file.set_times(FileTimes::new().set_modified(modified)))
            .map_err(|e| e.to_string())?;
        let after = fs::metadata(path).map_err(|e| e.to_string())?;
        if after.len() != before.len() || after.modified().map_err(|e| e.to_string())? != modified {
            return Err(
                "Synthetic change failed to preserve exact size and modification time".into(),
            );
        }
    }
    Ok(count)
}

fn emit(output: &Value) -> Result<(), String> {
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, output).map_err(|error| error.to_string())?;
    stdout.write_all(b"\n").map_err(|error| error.to_string())?;
    stdout.flush().map_err(|error| error.to_string())
}

fn finish_owned_run(
    directory: OwnedDirectory,
    control: &Control,
    outcome: Result<Value, String>,
) -> Value {
    let retained_path = directory.path.clone();
    let cleanup = directory.close();
    match (outcome, cleanup) {
        (Ok(mut result), Ok(())) => match control.finish_after_cleanup() {
            Ok(()) => {
                result["containerCleanup"] = json!("verified-removed");
                result["runId"] = json!(control.run_id());
                result
            }
            Err(error) => json!({"schemaVersion": 1, "kind": "scanner-only-ab-stopped",
                "runId": control.run_id(), "outcome": "cancelled", "reason": error,
                "containerCleanup": "verified-removed", "containerPath": retained_path}),
        },
        (outcome, cleanup) => {
            let error = outcome.err().unwrap_or_else(|| "Cleanup failed".into());
            json!({"schemaVersion": 1, "kind": "scanner-only-ab-stopped",
                "runId": control.run_id(),
                "outcome": if control.cancellation_reason().is_some() { "cancelled" } else { "failed" },
                "reason": error, "containerPath": retained_path,
                "containerCleanup": if cleanup.is_ok() { "verified-removed" } else { "failed-retained" },
                "cleanupError": cleanup.err()})
        }
    }
}

fn run() -> Result<Value, String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let smoke = match args.as_slice() {
        [mode] if mode == "--smoke" => true,
        [mode] if mode == "--measure" => false,
        _ => {
            return Err(
                "Use --smoke or --measure; arbitrary filesystem roots are not accepted".into(),
            )
        }
    };
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("No generated workspace")?;
    hangar_fs::validate_local_scan_root(workspace).map_err(|error| error.to_string())?;
    let marker: Value = serde_json::from_slice(
        &fs::read(workspace.join("preparation.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if marker["kind"] != "scanner-only-ab-preparation" {
        return Err("Not a generated QA workspace".into());
    }
    // Always a newly created unique container, never an existing `fixtures` path.
    let fixture_directory = OwnedDirectory::create(workspace, "fixtures-run-")?;
    let control = Control::new(format!(
        "{}-{}",
        std::process::id(),
        fixture_directory
            .path
            .file_name()
            .unwrap()
            .to_string_lossy()
    ));
    let reader = control.clone();
    std::thread::spawn(move || reader.read_commands(std::io::stdin().lock()));
    let mode = if smoke { "smoke" } else { "measure" };
    let outcome = (|| {
        let container = fixture_directory.ownership_evidence()?;
        emit(
            &json!({"schemaVersion": 1, "kind": "scanner-only-ab-setup", "protocolVersion": 1,
            "runId": control.run_id(), "pid": std::process::id(), "mode": mode,
            "container": container, "preparationDirectory": workspace,
            "note": "Setup only; no timed scan is authorized."}),
        )?;
        let setup_start = Instant::now();
        let mut prepared_fixtures = Vec::new();
        for name in ["metadata", "context", "build-heavy"] {
            prepared_fixtures.push(generate(&fixture_directory.path, name, smoke, &control)?);
        }
        let setup_us = us(setup_start.elapsed());
        let fixture_evidence = prepared_fixtures.iter().map(|fixture| {
            Ok(json!({"name": fixture.name, "files": fixture.count, "bytes": fixture.bytes,
                "generationUs": fixture.generation_us, "ownership": fixture.directory.ownership_evidence()?}))
        }).collect::<Result<Vec<Value>, String>>()?;
        let ready = json!({"schemaVersion": 1, "kind": "scanner-only-ab-ready", "protocolVersion": 1,
            "runId": control.run_id(), "pid": std::process::id(), "mode": mode,
            "expectedPairs": if smoke { 45 } else { 117 }, "container": container,
            "fixtures": fixture_evidence, "setupElapsedUs": setup_us,
            "preparation": {"directory": workspace, "preparedAt": marker["preparedAt"],
                "gitCommit": marker["gitCommit"], "candidateSourceSha256": marker["candidateSourceSha256"]},
            "startCommand": format!("start {}", control.run_id()), "cancelCommand": "cancel"});
        control.publish_ready(|| emit(&ready))?;
        let barrier_start = Instant::now();
        control.wait_for_start()?;
        let barrier_us = us(barrier_start.elapsed());
        control.check()?;
        for fixture in &prepared_fixtures {
            fixture.directory.validate()?;
        }
        let measured_start = Instant::now();
        let mut result = benchmark(prepared_fixtures, smoke, &control)?;
        result["protocolVersion"] = json!(1);
        result["timingPhases"] = json!({"setupElapsedUs": setup_us,
            "barrierWaitUs": barrier_us, "measurementPhaseElapsedUs": us(measured_start.elapsed())});
        Ok(result)
    })();
    Ok(finish_owned_run(fixture_directory, &control, outcome))
}

fn benchmark(
    prepared_fixtures: Vec<Fixture>,
    smoke: bool,
    control: &Control,
) -> Result<Value, String> {
    let mut records = Vec::new();
    let mut fixtures = Vec::new();
    let repeats = if smoke { 1 } else { 7 };
    // Keep every scanner call/checkpoint untouched. Administrative cancellation
    // is checked between pairs, never inserted into a timed scanner callback.
    let pair =
        |root: &Path, name: &str, phase: &str, workers, index, warmup, estimating, cancel_at| {
            control.check()?;
            let result = pair(
                root, name, phase, workers, index, warmup, estimating, cancel_at,
            )?;
            control.check()?;
            Ok::<Value, String>(result)
        };
    for fixture in prepared_fixtures {
        control.check()?;
        let name = fixture.name.as_str();
        let generation_us = fixture.generation_us;
        let initial_record = records.len();
        for workers in [1, 4] {
            records.push(pair(
                &fixture.root,
                name,
                "initial-full",
                workers,
                (workers == 4) as usize,
                false,
                false,
                None,
            )?);
            records.push(pair(
                &fixture.root,
                name,
                "unchanged-full",
                workers,
                0,
                true,
                false,
                None,
            )?);
            for index in 1..=repeats {
                records.push(pair(
                    &fixture.root,
                    name,
                    "unchanged-full",
                    workers,
                    index,
                    false,
                    false,
                    None,
                )?);
            }
        }
        let initial_digest = assert_stable_full_runs(&records[initial_record..])?;
        records.push(pair(
            &fixture.root,
            name,
            "estimate-full",
            1,
            0,
            false,
            true,
            None,
        )?);
        // Estimation intentionally skips opaque cache contents; this fixture
        // cannot reach checkpoint 64 in that phase. Label its early stop honestly.
        let estimate_checkpoint = if name == "build-heavy" { 2 } else { 64 };
        records.push(pair(
            &fixture.root,
            name,
            &format!("estimate-cancel-checkpoint-{estimate_checkpoint}"),
            1,
            1,
            false,
            true,
            Some(estimate_checkpoint),
        )?);
        records.push(pair(
            &fixture.root,
            name,
            "inventory-cancel-checkpoint-64",
            1,
            0,
            false,
            false,
            Some(64),
        )?);
        let changed = change_one_percent(&fixture, control)?;
        let changed_record = records.len();
        for workers in [1, 4] {
            records.push(pair(
                &fixture.root,
                name,
                "changed-first-full",
                workers,
                (workers == 4) as usize,
                false,
                false,
                None,
            )?);
            records.push(pair(
                &fixture.root,
                name,
                "changed-full",
                workers,
                0,
                true,
                false,
                None,
            )?);
            for index in 1..=repeats {
                records.push(pair(
                    &fixture.root,
                    name,
                    "changed-full",
                    workers,
                    index,
                    false,
                    false,
                    None,
                )?);
            }
        }
        let changed_digest = assert_stable_full_runs(&records[changed_record..])?;
        if name == "context" && initial_digest == changed_digest {
            return Err(
                "Changed synthetic Markdown bytes did not change the rendered inventory digest"
                    .into(),
            );
        }
        fixture.directory.close()?;
        fixtures.push(json!({"name": name, "files": fixture.count, "bytes": fixture.bytes,
            "changedFiles": changed, "changePreservedSizeAndMtime": true, "generationUs": generation_us,
            "cleanup": "verified-removed"}));
    }
    Ok(
        json!({"schemaVersion": 1, "kind": "scanner-only-ab-result", "mode": if smoke { "smoke" } else { "measure" },
        "syntheticInputs": true, "allPairsEquivalent": true, "repeats": repeats, "fixtures": fixtures, "records": records,
        "boundary": "Scanner-to-digest only, including measured callback overhead. Initial means first scan of this generated fixture/configuration, NOT cold OS cache. Unchanged/changed runs intentionally pass no body fingerprints, matching interactive full reads; no SQLite, cancel-token JobStore, IPC, UI or installed-product proof. Serial checkpoint cancellation does not prove final-worker or blocked-I/O Stop latency. CPU and peak memory are not measured."}),
    )
}

fn main() {
    match run() {
        Ok(output) => {
            let complete = output["kind"] == "scanner-only-ab-result";
            if let Err(error) = emit(&output) {
                eprintln!("Could not publish native QA outcome: {error}");
                std::process::exit(1);
            }
            if !complete {
                std::process::exit(2);
            }
        }
        Err(error) => {
            eprintln!("Synthetic scanner comparison failed: {error}");
            std::process::exit(1);
        }
    }
}
