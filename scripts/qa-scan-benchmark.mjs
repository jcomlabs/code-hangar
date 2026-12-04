/** QA-only synthetic scanner A/B. `prepare` does no compilation or scanning.
 * `smoke` / `measure` are explicit resource-consuming phases, never automatic. */
import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { runControlled } from "./qa-scan-benchmark-control.mjs";
import { createLocalGitBoundary, sanitizedChildEnvironment } from "./local-git-boundary.mjs";

const root = fs.realpathSync(fileURLToPath(new URL("..", import.meta.url)));
const localGit = createLocalGitBoundary(root);
const baselineCommit = "229aa4d8b8636bdbbc046d945e8f6daf37fba5ae";
const baselineSourceSha256 = "e675bfb3a9d1c6b0db4ee39bd7951d5a330ca24195ae051531889d774be43034";
// Exact reviewed test tail, INCLUDING its closing brace and everything after it.
// Pinning that tail avoids mistaking later production items for cfg(test) code.
const reviewedCandidateTestTailSha256 = "b2efe585a818e77c6a5cd682b5bcfd5b80cd038fe768cc5981c4652810f583e2";
const sha = (value) => createHash("sha256").update(value).digest("hex");
const normalized = (value) => value.replace(/\r\n/g, "\n");

function replaceOnce(text, before, after) {
  assert.equal(text.split(before).length, 2, "Reviewed metadata optimization shape drifted");
  return text.replace(before, after);
}

export function assertOptimizationOnly(baseline, candidate) {
  assert.equal(sha(normalized(baseline)), baselineSourceSha256, "Baseline source differs from the exact reviewed Git object");
  let expected = normalized(baseline);
  expected = replaceOnce(expected, "&marker_path,\n                            Some(\"Directory item limit reached\".to_string()),",
    "&marker_path,\n                            None,\n                            Some(\"Directory item limit reached\".to_string()),");
  expected = replaceOnce(expected, "fn scanned_item_for_path(\n    root: &Path,\n    absolute_path: &Path,\n    scan_error:",
    "fn scanned_item_for_path(\n    root: &Path,\n    absolute_path: &Path,\n    known_item_kind: Option<&str>,\n    scan_error:");
  expected = replaceOnce(expected, '    let item_kind = if absolute_path.is_dir() {\n        "directory"\n    } else {\n        "file"\n    };',
    '    // The streaming walker already supplies the type it will record. Retain the\n    // full identity inspection above, but avoid a second metadata query merely\n    // to infer a type that the caller would immediately overwrite.\n    let item_kind = known_item_kind.unwrap_or_else(|| {\n        if absolute_path.is_dir() {\n            "directory"\n        } else {\n            "file"\n        }\n    });');
  expected = replaceOnce(expected, '    let mut item = scanned_item_for_path(root, absolute_path, None);\n    item.item_kind = item_kind.to_string();',
    '    let mut item = scanned_item_for_path(root, absolute_path, Some(item_kind), None);');
  const parts = (source) => {
    const pieces = normalized(source).split("#[cfg(test)]\nmod tests {");
    assert.equal(pieces.length, 2, "Review the production/test source boundary");
    return pieces;
  };
  const candidateParts = parts(candidate);
  assert.equal(sha(candidateParts[1]), reviewedCandidateTestTailSha256, "Review the changed test-module tail or trailing production code; no suffix is ignored");
  assert.equal(parts(expected)[0], candidateParts[0], "Candidate differs beyond the reviewed known-item-kind optimization");
}

export function command(executable, args, options = {}) {
  const { env = process.env, ...spawnOptions } = options;
  const result = spawnSync(executable, args, {
    cwd: root,
    encoding: "utf8",
    windowsHide: true,
    maxBuffer: 64 * 1024 * 1024,
    ...spawnOptions,
    env: sanitizedChildEnvironment(env),
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${path.basename(executable)} failed (${result.status}):\nstdout:\n${result.stdout}\nstderr:\n${result.stderr}`);
  return result;
}

export function gitCommand(args) {
  return { stdout: localGit.run(args) };
}

function assertInside(parent, child) {
  const relative = path.relative(fs.realpathSync(parent), fs.realpathSync(child));
  assert.ok(relative && relative !== ".." && !relative.startsWith(`..${path.sep}`) && !path.isAbsolute(relative), "QA output must stay inside its exact parent");
}

function qaDirectory() {
  const target = path.join(root, "target");
  assertInside(root, target);
  const qa = path.join(target, "qa");
  if (fs.existsSync(qa)) assertInside(target, qa);
  const directory = path.join(qa, "scan-benchmark");
  if (fs.existsSync(directory)) assertInside(target, directory);
  fs.mkdirSync(directory, { recursive: true });
  assertInside(target, directory);
  return directory;
}

function writeNew(directory, relative, content) {
  const output = path.join(directory, relative);
  fs.mkdirSync(path.dirname(output), { recursive: true });
  if (path.dirname(output) !== directory) assertInside(directory, path.dirname(output));
  fs.writeFileSync(output, content, { flag: "wx" });
}

function fingerprint(relative) {
  return { path: relative, sha256: sha(fs.readFileSync(path.join(root, relative))) };
}

export function prepare() {
  const directory = qaDirectory();
  const destination = path.join(directory, `prepared-${new Date().toISOString().replace(/[:.]/g, "-")}-${randomUUID().slice(0, 8)}`);
  fs.mkdirSync(destination);
  assertInside(directory, destination);
  const inputPaths = ["Cargo.toml", "Cargo.lock", "crates/hangar-core/Cargo.toml", "crates/hangar-core/src/lib.rs",
    "crates/hangar-protect/Cargo.toml", "crates/hangar-protect/src/lib.rs", "crates/hangar-fs/Cargo.toml", "crates/hangar-fs/src/lib.rs",
    "scripts/qa-scan-benchmark.rs", "scripts/qa-scan-benchmark-files.rs", "scripts/qa-scan-benchmark-control.rs",
    "scripts/qa-scan-benchmark.mjs", "scripts/qa-scan-benchmark-control.mjs", "scripts/local-git-boundary.mjs"];
  const inputs = inputPaths.map(fingerprint);
  const old = gitCommand(["show", `${baselineCommit}:crates/hangar-fs/src/lib.rs`]).stdout;
  const current = fs.readFileSync(path.join(root, "crates/hangar-fs/src/lib.rs"), "utf8");
  assertOptimizationOnly(old, current);
  const originalFsManifest = fs.readFileSync(path.join(root, "crates/hangar-fs/Cargo.toml"), "utf8");
  assert.equal(normalized(gitCommand(["show", `${baselineCommit}:crates/hangar-fs/Cargo.toml`]).stdout), normalized(originalFsManifest), "Scanner dependency manifest drifted since baseline");
  for (const crate of ["hangar-core", "hangar-protect", "hangar-fs"]) {
    for (const file of ["Cargo.toml", "src/lib.rs"]) {
      writeNew(destination, `crates/${crate}/${file}`, fs.readFileSync(path.join(root, `crates/${crate}/${file}`)));
    }
  }
  writeNew(destination, "crates/hangar-fs-baseline/src/lib.rs", old);
  writeNew(destination, "crates/hangar-fs-baseline/Cargo.toml", replaceOnce(originalFsManifest, 'name = "hangar-fs"', 'name = "hangar-fs-baseline"'));
  const rootManifest = fs.readFileSync(path.join(root, "Cargo.toml"), "utf8");
  const inherited = rootManifest.slice(rootManifest.indexOf("[workspace.package]"));
  assert.ok(inherited.startsWith("[workspace.package]"), "Workspace inheritance missing");
  writeNew(destination, "Cargo.toml", '[workspace]\nmembers = ["crates/hangar-core", "crates/hangar-protect", "crates/hangar-fs", "crates/hangar-fs-baseline", "runner"]\nresolver = "2"\n\n' + inherited);
  writeNew(destination, "Cargo.lock", fs.readFileSync(path.join(root, "Cargo.lock")));
  writeNew(destination, "runner/Cargo.toml", '[package]\nname = "qa-scan-benchmark"\nversion = "0.0.0"\nedition.workspace = true\npublish = false\n\n[dependencies]\nhangar-core = { path = "../crates/hangar-core" }\nhangar-fs = { path = "../crates/hangar-fs" }\nhangar-fs-baseline = { path = "../crates/hangar-fs-baseline" }\nblake3.workspace = true\nserde_json.workspace = true\ntempfile.workspace = true\n');
  writeNew(destination, "runner/src/main.rs", fs.readFileSync(path.join(root, "scripts/qa-scan-benchmark.rs")));
  writeNew(destination, "runner/src/qa-scan-benchmark-files.rs", fs.readFileSync(path.join(root, "scripts/qa-scan-benchmark-files.rs")));
  writeNew(destination, "runner/src/qa-scan-benchmark-control.rs", fs.readFileSync(path.join(root, "scripts/qa-scan-benchmark-control.rs")));
  const snapshotPaths = ["Cargo.toml", "runner/Cargo.toml", "runner/src/main.rs", "runner/src/qa-scan-benchmark-files.rs", "runner/src/qa-scan-benchmark-control.rs", ...["hangar-core", "hangar-protect", "hangar-fs", "hangar-fs-baseline"].flatMap((crate) => [`crates/${crate}/Cargo.toml`, `crates/${crate}/src/lib.rs`])];
  const provenance = {
    schemaVersion: 1, kind: "scanner-only-ab-preparation", preparedAt: new Date().toISOString(), directory: destination,
    gitCommit: gitCommand(["rev-parse", "HEAD"]).stdout.trim(),
    workingTreeDirty: Boolean(gitCommand(["status", "--porcelain", "--untracked-files=normal"]).stdout.trim()),
    baseline: { commit: baselineCommit, sourceSha256: sha(old) }, candidateSourceSha256: sha(current),
    sourceEquivalence: "Exact baseline Git source; only four reviewed production edits and the exact pinned test-module tail are admitted. No trailing source is ignored.",
    inputs, snapshots: snapshotPaths.map((relative) => ({ path: relative, sha256: sha(fs.readFileSync(path.join(destination, relative))) })),
    nativeExecution: "not-run", boundary: "Prepared source only. No Rust compile, fixture generation, scan, speedup or installed-product evidence."
  };
  for (const evidence of inputs) assert.equal(fingerprint(evidence.path).sha256, evidence.sha256, "Source changed during preparation");
  writeNew(destination, "preparation.json", `${JSON.stringify(provenance, null, 2)}\n`);
  const pointer = path.join(directory, "latest-preparation.json");
  if (fs.existsSync(pointer)) {
    assert.ok(!fs.lstatSync(pointer).isSymbolicLink());
    assert.equal(JSON.parse(fs.readFileSync(pointer, "utf8")).kind, provenance.kind);
  }
  const temporary = path.join(directory, `${randomUUID()}.tmp`);
  fs.writeFileSync(temporary, `${JSON.stringify(provenance, null, 2)}\n`, { flag: "wx" });
  fs.renameSync(temporary, pointer);
  return provenance;
}

export function registryPackages(lockfile) {
  return new Map(normalized(lockfile).split("[[package]]").slice(1).flatMap((block) => {
    const read = (key) => new RegExp(`^${key} = "([^"]+)"`, "m").exec(block)?.[1];
    const name = read("name"), version = read("version"), source = read("source"), checksum = read("checksum");
    return source?.startsWith("registry+") ? [[`${name}@${version}`, { source, checksum }]] : [];
  }));
}

export function summarise(records) {
  const groups = new Map();
  for (const record of records.filter((item) => !item.warmup)) {
    assert.equal(record.equivalent, true);
    const key = `${record.fixture}/${record.phase}/${record.workers}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(record);
  }
  const stats = (values) => {
    const sorted = [...values].sort((a, b) => a - b);
    return { medianUs: sorted[Math.floor(sorted.length / 2)], minUs: sorted[0], maxUs: sorted.at(-1) };
  };
  return [...groups.entries()].map(([group, rows]) => {
    const baseline = stats(rows.map((row) => row.baseline.elapsedUs));
    const candidate = stats(rows.map((row) => row.candidate.elapsedUs));
    return { group, pairs: rows.length, baseline, candidate,
      candidateMedianChangePercent: baseline.medianUs ? 100 * (candidate.medianUs - baseline.medianUs) / baseline.medianUs : null };
  });
}

export async function execute(mode, { input = process.stdin, onEvent } = {}) {
  assert.ok(["smoke", "measure"].includes(mode));
  assert.equal(process.platform, "win32");
  const directory = qaDirectory();
  const pointer = path.join(directory, "latest-preparation.json");
  assert.ok(!fs.lstatSync(pointer).isSymbolicLink());
  const prepared = JSON.parse(fs.readFileSync(pointer, "utf8"));
  assert.equal(prepared.kind, "scanner-only-ab-preparation");
  const destination = prepared.directory;
  assertInside(directory, destination);
  assert.equal(fs.readFileSync(path.join(destination, "preparation.json"), "utf8"), fs.readFileSync(pointer, "utf8"));
  const verify = () => {
    for (const evidence of prepared.inputs) assert.equal(fingerprint(evidence.path).sha256, evidence.sha256, `Re-prepare changed source: ${evidence.path}`);
    for (const evidence of prepared.snapshots) assert.equal(sha(fs.readFileSync(path.join(destination, evidence.path))), evidence.sha256, `Snapshot drift: ${evidence.path}`);
  };
  verify();
  assert.ok(process.env.RUSTUP_HOME && process.env.CARGO_HOME, "Existing audited Rust toolchain/cache required");
  const bin = path.join(process.env.RUSTUP_HOME, "toolchains", "stable-x86_64-pc-windows-msvc", "bin");
  const cargo = path.join(bin, "cargo.exe"), rustc = path.join(bin, "rustc.exe");
  assert.ok(fs.existsSync(cargo) && fs.existsSync(rustc));
  const target = path.join(directory, "build-target");
  if (fs.existsSync(target)) assertInside(directory, target);
  const env = { ...process.env, RUSTC: rustc, CARGO_NET_OFFLINE: "true", CARGO_TARGET_DIR: target };
  const manifest = path.join(destination, "Cargo.toml");
  // Resolve only the generated workspace's added QA packages. No repository
  // lockfile is edited. Before compiling, reject any registry-version drift.
  command(cargo, ["metadata", "--manifest-path", manifest, "--offline", "--format-version", "1"], { env });
  const originalPackages = registryPackages(fs.readFileSync(path.join(root, "Cargo.lock"), "utf8"));
  for (const [key, value] of registryPackages(fs.readFileSync(path.join(destination, "Cargo.lock"), "utf8"))) {
    assert.deepEqual(value, originalPackages.get(key), `Dependency drift from repository lock: ${key}`);
  }
  const nativeTestArgs = ["test", "--manifest-path", manifest, "--target-dir", target, "--locked", "--offline", "--release", "-j", "1", "-p", "qa-scan-benchmark", "--", "--test-threads=1"];
  const nativeTestStart = Date.now();
  const nativeTests = command(cargo, nativeTestArgs, { env });
  const nativeTestElapsedMs = Date.now() - nativeTestStart;
  const passedTests = /test result: ok\. (\d+) passed; 0 failed;/.exec(nativeTests.stdout)?.[1];
  assert.ok(Number(passedTests) >= 12, "The ownership/cleanup and control-protocol native tests must actually run before scanning");
  if (nativeTests.stderr) process.stderr.write(nativeTests.stderr);
  const buildArgs = ["build", "--manifest-path", manifest, "--target-dir", target, "--locked", "--offline", "--release", "-j", "1", "-p", "qa-scan-benchmark"];
  const buildStart = Date.now();
  const build = command(cargo, buildArgs, { env });
  if (build.stderr) process.stderr.write(build.stderr);
  const buildElapsedMs = Date.now() - buildStart;
  const executable = path.join(target, "release", "qa-scan-benchmark.exe");
  const executableSha256 = sha(fs.readFileSync(executable));
  const started = Date.now();
  const run = await runControlled(executable, [`--${mode}`], { cwd: root, env, input,
    onEvent: onEvent ?? ((event) => {
      if (event.kind !== "scanner-only-ab-result") process.stdout.write(`${JSON.stringify(event)}\n`);
    }),
    verifyReady: (ready) => {
      verify();
      assert.equal(ready.mode, mode);
      assert.equal(ready.expectedPairs, mode === "smoke" ? 45 : 117);
      assert.equal(path.resolve(ready.preparation.directory), path.resolve(destination));
      assert.equal(ready.preparation.preparedAt, prepared.preparedAt);
      assert.equal(ready.preparation.gitCommit, prepared.gitCommit);
      assert.equal(ready.preparation.candidateSourceSha256, prepared.candidateSourceSha256);
      assert.deepEqual(ready.fixtures.map(({ name, files }) => [name, files]), mode === "smoke"
        ? [["metadata", 122], ["context", 124], ["build-heavy", 242]]
        : [["metadata", 50_002], ["context", 5_130], ["build-heavy", 100_002]]);
      assertInside(destination, ready.container.path);
      for (const proof of [ready.container, ...ready.fixtures.map((fixture) => fixture.ownership)]) {
        assert.equal(proof.proof, "captured-at-create-and-revalidated-in-owning-process");
        assert.ok(proof.volume && proof.inode);
      }
      for (const fixture of ready.fixtures) assertInside(ready.container.path, fixture.ownership.path);
    },
    verifyStart: () => {
      // Source checks happen during the barrier, not inside native scan timing.
      verify();
      assert.equal(sha(fs.readFileSync(executable)), executableSha256, "Runner changed while awaiting authorization");
    },
  });
  const native = run.native;
  if (run.protocolError || run.code !== 0 || native?.kind !== "scanner-only-ab-result") {
    const status = { schemaVersion: 1, kind: "scanner-only-ab-status", mode,
      nativeExecution: "not-completed", generatedAt: new Date().toISOString(),
      setup: run.setup, ready: run.ready, nativeOutcome: native,
      nativeExit: run.code, signal: run.signal, protocolError: run.protocolError,
      commandSent: run.commandSent, inputEnded: run.inputEnded, stderr: run.stderr,
      executionElapsedMs: Date.now() - started, provenance: prepared,
      boundary: "No successful measurement published. Cleanup is proven only by the native terminal outcome; readiness paths are not permission to adopt or delete old fixtures." };
    const statusOutput = path.join(destination, `status-${mode}-${new Date().toISOString().replace(/[:.]/g, "-")}.json`);
    fs.writeFileSync(statusOutput, `${JSON.stringify(status, null, 2)}\n`, { flag: "wx" });
    return { statusOutput, mode, nativeExecution: "not-completed", nativeExit: run.code,
      containerCleanup: native?.containerCleanup ?? "unverified", protocolError: run.protocolError };
  }
  assert.equal(native.kind, "scanner-only-ab-result");
  assert.equal(native.allPairsEquivalent, true);
  assert.equal(native.mode, mode);
  assert.equal(native.records.length, mode === "smoke" ? 45 : 117);
  assert.equal(native.containerCleanup, "verified-removed");
  assert.ok(native.fixtures.every((fixture) => fixture.cleanup === "verified-removed"));
  verify();
  const result = { ...native, summary: summarise(native.records), provenance: { ...prepared,
    nativeExecution: "passed", generatedAt: new Date().toISOString(), buildElapsedMs, executionElapsedMs: Date.now() - started,
    readiness: run.ready, authorization: { command: run.commandSent, protocolVersion: 1 },
    nativeRegressionTests: { passed: Number(passedTests), elapsedMs: nativeTestElapsedMs, executable: cargo, args: nativeTestArgs },
    toolchain: command(rustc, ["--version", "--verbose"]).stdout.trim(), command: { executable: cargo, args: buildArgs },
    executionCommand: { executable, args: [`--${mode}`] }, executableSha256,
    generatedLockfileSha256: sha(fs.readFileSync(path.join(destination, "Cargo.lock"))),
    boundary: native.boundary } };
  const output = path.join(destination, `result-${mode}-${new Date().toISOString().replace(/[:.]/g, "-")}.json`);
  fs.writeFileSync(output, `${JSON.stringify(result, null, 2)}\n`, { flag: "wx" });
  return { output, mode, nativeExecution: "passed", equivalentPairs: result.records.length, buildElapsedMs,
    executionElapsedMs: result.provenance.executionElapsedMs, timingPhases: native.timingPhases, summary: result.summary };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  assert.ok(args.length === 1 && ["prepare", "smoke", "measure"].includes(args[0]), "Use prepare, smoke or measure; no arbitrary paths");
  const output = args[0] === "prepare" ? prepare() : await execute(args[0]);
  process.stdout.write(`${JSON.stringify(output, null, 2)}\n`);
  if (args[0] !== "prepare" && output.nativeExecution !== "passed") process.exitCode = 2;
}
