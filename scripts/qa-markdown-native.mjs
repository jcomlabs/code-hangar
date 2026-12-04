/** QA only. Extract fixed repository-owned synthetic input without evaluating TS,
 * run the actual renderer offline, then publish provenance-labelled output under
 * this worktree's target/qa. No arbitrary input/output path arguments are accepted. */
import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { createLocalGitBoundary, sanitizedChildEnvironment } from "./local-git-boundary.mjs";

const root = fs.realpathSync(fileURLToPath(new URL("..", import.meta.url)));
const localGit = createLocalGitBoundary(root);
const inputPath = "apps/desktop/src/__tests__/fixtures/markdown-fidelity-corpus.ts";
const sha256 = (value) => createHash("sha256").update(value).digest("hex");

export function extractSyntheticCases(source, expectedCount = 27) {
  const syntax = ts.createSourceFile(inputPath, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  assert.equal(syntax.parseDiagnostics.length, 0, "Synthetic corpus must parse without recovery");
  const declarations = syntax.statements.filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter((declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === "MARKDOWN_FIDELITY_CORPUS");
  assert.equal(declarations.length, 1, "Expected exactly one fixed synthetic corpus declaration");
  const array = declarations[0].initializer;
  assert.ok(array && ts.isArrayLiteralExpression(array), "Synthetic corpus must be a literal array");
  const cases = array.elements.map((entry) => {
    assert.ok(ts.isObjectLiteralExpression(entry), "Synthetic case must be a literal object");
    const read = (name) => {
      const properties = entry.properties.filter((property) => ts.isPropertyAssignment(property)
        && (ts.isIdentifier(property.name) || ts.isStringLiteral(property.name)) && property.name.text === name);
      assert.equal(properties.length, 1, `Synthetic case must contain one ${name}`);
      const value = properties[0].initializer;
      assert.ok(ts.isStringLiteral(value) || ts.isNoSubstitutionTemplateLiteral(value), `${name} must be a string literal, never evaluated code`);
      return value.text;
    };
    assert.ok(entry.properties.every(ts.isPropertyAssignment), "Synthetic cases must not use spread, methods or getters");
    const id = read("id");
    const markdown = read("source");
    assert.match(id, /^[a-z0-9-]+$/, "Synthetic ids must be simple reviewed labels");
    assert.ok(Buffer.byteLength(markdown, "utf8") <= 8192, "Synthetic case is too large");
    return { id, source: markdown };
  });
  assert.equal(cases.length, expectedCount, "Corpus changed: review native semantic assertions before regenerating");
  assert.equal(new Set(cases.map((sample) => sample.id)).size, cases.length, "Synthetic case ids must be unique");
  return cases;
}

function command(executable, args, options = {}) {
  const { env = process.env, ...spawnOptions } = options;
  const result = spawnSync(executable, args, {
    cwd: root,
    encoding: "utf8",
    windowsHide: true,
    maxBuffer: 8 * 1024 * 1024,
    ...spawnOptions,
    env: sanitizedChildEnvironment(env),
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${path.basename(executable)} failed (${result.status}): ${result.stderr || result.stdout}`);
  return result;
}

function gitCommand(args) {
  return { stdout: localGit.run(args) };
}

function fingerprint(relativePath) {
  return { path: relativePath, sha256: sha256(fs.readFileSync(path.join(root, relativePath))) };
}

function assertInsideRoot(absolutePath) {
  const relative = path.relative(root, fs.realpathSync(absolutePath));
  assert.ok(relative && !relative.startsWith(`..${path.sep}`) && relative !== ".." && !path.isAbsolute(relative), "QA path must remain inside this exact worktree");
}

function publish(artifact) {
  const target = path.join(root, "target");
  assertInsideRoot(target);
  const qa = path.join(target, "qa");
  if (fs.existsSync(qa)) assertInsideRoot(qa);
  const directory = path.join(qa, "markdown-renderer");
  if (fs.existsSync(directory)) assertInsideRoot(directory);
  fs.mkdirSync(directory, { recursive: true });
  assertInsideRoot(directory);
  const latest = path.join(directory, "native-corpus.json");
  if (fs.existsSync(latest)) {
    assert.ok(!fs.lstatSync(latest).isSymbolicLink(), "Do not overwrite a linked artifact");
    const previous = JSON.parse(fs.readFileSync(latest, "utf8"));
    assert.equal(previous.provenance?.kind, "native-renderer-corpus", "Do not overwrite an unrelated file");
  }
  const serialized = `${JSON.stringify(artifact, null, 2)}\n`;
  const stamp = artifact.provenance.generatedAt.replace(/[:.]/g, "-");
  const archived = path.join(directory, `native-corpus-${stamp}.json`);
  fs.writeFileSync(archived, serialized, { encoding: "utf8", flag: "wx" });
  const temporary = path.join(directory, `native-corpus-${randomUUID()}.tmp`);
  fs.writeFileSync(temporary, serialized, { encoding: "utf8", flag: "wx" });
  fs.renameSync(temporary, latest);
  return { latest, archived };
}

export function runNativeCorpus() {
  assert.equal(process.argv.length, 2, "Usage: node scripts/qa-markdown-native.mjs (no document paths)");
  assert.equal(process.platform, "win32", "This isolated native QA command currently targets the audited Windows cache");
  assert.ok(process.env.RUSTUP_HOME && process.env.CARGO_HOME, "Use the existing local Rust toolchain and crate cache");
  // Direct installed toolchain executables avoid rustup fetching another toolchain.
  const toolchainBin = path.join(process.env.RUSTUP_HOME, "toolchains", "stable-x86_64-pc-windows-msvc", "bin");
  const cargo = path.join(toolchainBin, "cargo.exe");
  const rustc = path.join(toolchainBin, "rustc.exe");
  assert.ok(fs.existsSync(cargo) && fs.existsSync(rustc), "The audited toolchain must already be installed");
  const cases = extractSyntheticCases(fs.readFileSync(path.join(root, inputPath), "utf8"));
  const lockfileText = fs.readFileSync(path.join(root, "Cargo.lock"), "utf8");
  const nativeParserVersion = /\[\[package\]\]\r?\nname = "pulldown-cmark"\r?\nversion = "([^"]+)"/.exec(lockfileText)?.[1];
  assert.equal(nativeParserVersion, "0.12.2", "Review native corpus expectations when the pinned parser changes");
  const inputs = {
    sourceCorpus: fingerprint(inputPath),
    rendererSource: fingerprint("crates/hangar-preview/src/lib.rs"),
    coreSource: fingerprint("crates/hangar-core/src/lib.rs"),
    harness: fingerprint("crates/hangar-preview/examples/qa_markdown_corpus.rs"),
    generator: fingerprint("scripts/qa-markdown-native.mjs"),
    gitBoundary: fingerprint("scripts/local-git-boundary.mjs"),
    crateManifest: fingerprint("crates/hangar-preview/Cargo.toml"),
    lockfile: fingerprint("Cargo.lock")
  };
  const target = path.join(root, "target");
  assertInsideRoot(target);
  const args = ["run", "--manifest-path", path.join(root, "Cargo.toml"), "--target-dir", target,
    "--locked", "--offline", "-p", "hangar-preview", "--example", "qa_markdown_corpus", "-j", "1"];
  const start = Date.now();
  const result = command(cargo, args, {
    env: { ...process.env, RUSTC: rustc, CARGO_NET_OFFLINE: "true", CARGO_TARGET_DIR: target },
    input: JSON.stringify({ schemaVersion: 1, cases })
  });
  if (result.stderr) process.stderr.write(result.stderr);
  const native = JSON.parse(result.stdout);
  assert.equal(native.schemaVersion, 1);
  assert.equal(native.renderer, "hangar-preview::render_markdown_safe");
  assert.equal(native.cases.length, cases.length);
  assert.ok(Number.isSafeInteger(native.assertionCount) && native.assertionCount >= cases.length * 4);
  for (const evidence of Object.values(inputs)) assert.equal(fingerprint(evidence.path).sha256, evidence.sha256, `${evidence.path} changed during native generation; output was not published`);
  const outputCases = native.cases.map((rendered, index) => {
    assert.equal(rendered.id, cases[index].id);
    assert.equal(typeof rendered.renderedHtml, "string");
    assert.ok(Array.isArray(rendered.headings) && rendered.headings.every((heading) => typeof heading === "string"));
    assert.ok(Array.isArray(rendered.links) && rendered.links.every((link) => typeof link.label === "string" && typeof link.target === "string" && typeof link.isRemote === "boolean"));
    assert.ok(Array.isArray(rendered.assertions) && rendered.assertions.length >= 4);
    return { id: rendered.id, source: cases[index].source, sourceSha256: sha256(cases[index].source),
      renderedHtml: rendered.renderedHtml, headings: rendered.headings, links: rendered.links, assertions: rendered.assertions };
  });
  const artifact = {
    schemaVersion: 1,
    provenance: {
      kind: "native-renderer-corpus", syntheticInputs: true, nativeExecution: "passed",
      generatedAt: new Date().toISOString(),
      gitCommit: gitCommand(["rev-parse", "HEAD"]).stdout.trim(),
      workingTreeDirty: gitCommand(["status", "--porcelain", "--untracked-files=normal"]).stdout.trim().length > 0,
      ...inputs,
      toolchain: command(rustc, ["--version", "--verbose"]).stdout.trim(),
      renderer: native.renderer, packageVersion: native.packageVersion, pulldownCmarkVersion: nativeParserVersion,
      command: { executable: cargo, args }, caseCount: outputCases.length,
      assertionCount: native.assertionCount, generationElapsedMs: Date.now() - start,
      boundary: "Actual Rust renderer output from repository-owned synthetic strings. Not native IPC, file IO, truncation, installed-app, WebView2, navigation, or UI acceptance proof."
    },
    cases: outputCases
  };
  const locations = publish(artifact);
  process.stdout.write(`${JSON.stringify({ ...locations, caseCount: outputCases.length, assertions: native.assertionCount, elapsedMs: artifact.provenance.generationElapsedMs, gitCommit: artifact.provenance.gitCommit, workingTreeDirty: artifact.provenance.workingTreeDirty }, null, 2)}\n`);
  return artifact;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) runNativeCorpus();
