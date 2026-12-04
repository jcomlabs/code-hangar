import assert from "node:assert/strict";
import fs from "node:fs";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { assertOptimizationOnly, command, gitCommand, registryPackages, summarise } from "./qa-scan-benchmark.mjs";
import { createLocalGitBoundary } from "./local-git-boundary.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const baseline = gitCommand(["show", "229aa4d8b8636bdbbc046d945e8f6daf37fba5ae:crates/hangar-fs/src/lib.rs"]).stdout;
const candidate = fs.readFileSync(new URL("../crates/hangar-fs/src/lib.rs", import.meta.url), "utf8");

test("local Git evidence ignores inherited repository, object, index, config, and executable selectors", () => {
  const expectedHead = gitCommand(["rev-parse", "HEAD"]).stdout.trim();
  const injected = {
    GIT_DIR: `${root}/decoy.git`,
    GIT_WORK_TREE: `${root}/decoy-worktree`,
    GIT_COMMON_DIR: `${root}/decoy-common.git`,
    GIT_INDEX_FILE: `${root}/decoy-index`,
    GIT_OBJECT_DIRECTORY: `${root}/decoy-objects`,
    GIT_ALTERNATE_OBJECT_DIRECTORIES: `${root}/decoy-alternates`,
    GIT_EXEC_PATH: `${root}/decoy-exec`,
    GIT_CEILING_DIRECTORIES: root,
    GIT_CONFIG_COUNT: "1",
    GIT_CONFIG_KEY_0: "core.hooksPath",
    GIT_CONFIG_VALUE_0: `${root}/decoy-hooks`,
    GIT_CONFIG_PARAMETERS: "'core.hooksPath=decoy'",
    GIT_ATTR_NOSYSTEM: "1",
    GIT_SSH_COMMAND: "decoy-ssh",
  };
  const previous = new Map(Object.keys(injected).map((key) => [key, process.env[key]]));
  try {
    Object.assign(process.env, injected);
    assert.equal(createLocalGitBoundary(root).run(["rev-parse", "HEAD"]).trim(), expectedHead);
  } finally {
    for (const [key, value] of previous) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
  }
});

test("failed native commands retain both test stdout and compiler stderr", () => {
  assert.throws(() => command(process.execPath, ["-e", 'process.stdout.write("TEST_FAILURE_DETAIL"); process.stderr.write("COMPILER_DETAIL"); process.exitCode = 1']), (error) => {
    assert.match(error.message, /TEST_FAILURE_DETAIL/);
    assert.match(error.message, /COMPILER_DETAIL/);
    return true;
  });
});

test("current scanner differs only by the reviewed optimization and exact approved test tail", () => {
  assert.doesNotThrow(() => assertOptimizationOnly(baseline, candidate));
  assert.doesNotThrow(() => assertOptimizationOnly(baseline, candidate.replace(/\r?\n/g, "\r\n")));
});

test("production after the test module, and any unreviewed tail, is never ignored", () => {
  assert.throws(() => assertOptimizationOnly(baseline, `${candidate}\npub const UNREVIEWED_PRODUCTION: usize = 1;\n`));
  assert.throws(() => assertOptimizationOnly(baseline, `${candidate}\n// Even a new comment requires a tail review.\n`));
  assert.throws(() => assertOptimizationOnly(baseline, candidate.replace("fn known_item_kind_preserves_identity_classification_and_error_markers", "fn changed_unreviewed_test")));
});

test("a production, gate, limit or baseline drift refuses the comparison", () => {
  assert.throws(() => assertOptimizationOnly(baseline, candidate.replace("pub const SCAN_BATCH_SIZE: usize = 5_000", "pub const SCAN_BATCH_SIZE: usize = 4_000")));
  assert.throws(() => assertOptimizationOnly(baseline, candidate.replace("let identity = inspect_path_identity(absolute_path);", "let identity = changed_identity(absolute_path);")));
  assert.throws(() => assertOptimizationOnly(baseline.replace("absolute_path.is_dir()", "absolute_path.is_file()"), candidate));
});

test("registry fingerprint identifies exact name, version, source and checksum", () => {
  const lock = '[[package]]\nname = "local"\nversion = "1"\n\n[[package]]\nname = "sample"\nversion = "2.3.4"\nsource = "registry+https://example.invalid/index"\nchecksum = "abc"\n';
  assert.deepEqual([...registryPackages(lock)], [["sample@2.3.4", { source: "registry+https://example.invalid/index", checksum: "abc" }]]);
});

test("summaries exclude warmup and report observed ranges, not a promised speedup", () => {
  const row = (a, b, warmup = false) => ({ fixture: "metadata", phase: "unchanged-full", workers: 1, equivalent: true, warmup,
    baseline: { elapsedUs: a }, candidate: { elapsedUs: b } });
  const [result] = summarise([row(9000, 1, true), row(100, 120), row(200, 200), row(150, 160)]);
  assert.equal(result.pairs, 3);
  assert.deepEqual(result.baseline, { medianUs: 150, minUs: 100, maxUs: 200 });
  assert.deepEqual(result.candidate, { medianUs: 160, minUs: 120, maxUs: 200 });
  assert.ok(result.candidateMedianChangePercent > 0, "Regression remains a positive elapsed-time change");
  assert.throws(() => summarise([{ ...row(1, 1), equivalent: false }]));
});
