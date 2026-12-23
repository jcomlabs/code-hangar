import { execFileSync, spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { delimiter, dirname, extname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { createLocalGitBoundary, sanitizedChildEnvironment } from "./local-git-boundary.mjs";

const sourceRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const audit = join(sourceRoot, "scripts", "publication-audit.mjs");
const prePushGuard = join(sourceRoot, "scripts", "pre-push-publication-guard.mjs");
const versionedHook = join(sourceRoot, ".githooks", "pre-push");
const git = resolveTool("git", sourceRoot);
const candidate = mkdtempSync(join(tmpdir(), "codehangar-publication-audit-"));
const historyCandidate = mkdtempSync(join(tmpdir(), "codehangar-publication-history-"));
const manifestFailureCandidate = mkdtempSync(join(tmpdir(), "codehangar-publication-manifest-failure-"));
const redirectedCandidate = mkdtempSync(join(tmpdir(), "codehangar-publication-redirect-"));
const hookCandidate = mkdtempSync(join(tmpdir(), "codehangar-publication-hook-"));

try {
  runGit(["init"], candidate);
  runGit(["config", "user.name", "JC-OM"], candidate);
  runGit(["config", "user.email", "268269267+JigSawPT@users.noreply.github.com"], candidate);
  runGit(["remote", "add", "origin", "https://github.com/jcomlabs/code-hangar.git"], candidate);

  writeFileSync(join(candidate, ".gitignore"), ".shadow/\n", "utf8");
  writeFileSync(join(candidate, "README.md"), "# Safe public candidate\n", "utf8");
  runGit(["add", ".gitignore", "README.md"], candidate);
  runGit(["commit", "-m", "Initial public snapshot"], candidate);

  const shadow = join(candidate, ".shadow");
  mkdirSync(shadow);
  // An invented list stands in for the maintainer's, which is never in the repository.
  const inventedTerms = join(shadow, "private-terms.json");
  writeFileSync(inventedTerms, JSON.stringify({ terms: ["invented-handle"], files: ["PRIVATE_NOTES.md", "docs/private-notes.md"] }), "utf8");
  process.env.CODEHANGAR_PRIVATE_TERMS = inventedTerms;
  const fakeGit = join(shadow, process.platform === "win32" ? "git.exe" : "git");
  writeFileSync(fakeGit, process.platform === "win32" ? "not a Windows executable" : "#!/bin/sh\nexit 97\n", "utf8");
  if (process.platform !== "win32") chmodSync(fakeGit, 0o755);

  const safe = runAudit(["--public-history"], candidate, shadow);
  assert(safe.status === 0, `safe candidate failed:\n${safe.stderr || safe.stdout}`);
  assert(safe.stdout.includes("Publication audit passed"), "safe candidate did not report success");

  const privateEmail = ["owner", "@", "personal.example"].join("");
  const privateHandle = "invented-handle";
  const remoteHost = ["audit-beacon", ".example"].join("");
  const remoteImage = ["https", "://", remoteHost, "/pixel.png"].join("");
  const privacyAndResourceCases = [
    [privateEmail, "private-email-address"],
    [privateEmail.replace("@", "&#64;"), "private-email-address"],
    [privateEmail.replace("@", "\\u0040"), "private-email-address"],
    [privateHandle, "private-term"],
    [privateHandle.replace("-", "&#45;"), "private-term"],
    [`<input type="image" src="${remoteImage}">`, "remote-image-reference"],
    [`<base href="${["https", "://", remoteHost, "/"].join("")}"><img src="pixel.png">`, "remote-image-reference"],
    [`<img src="${["ht", "tps"].join("")}:\\\\${remoteHost}\\pixel.png">`, "remote-image-reference"],
  ];
  for (const [body, expectedKind] of privacyAndResourceCases) {
    const fixture = join(candidate, "adversarial.md");
    writeFileSync(fixture, `${body}\n`, "utf8");
    const result = runAudit([], candidate, shadow);
    assert(result.status !== 0 && result.stderr.includes(expectedKind),
      "an encoded privacy identifier or browser resource passed the publication audit");
    assert(!result.stderr.includes(body) && !result.stderr.includes(candidate),
      "publication audit disclosed an adversarial fixture");
    rmSync(fixture);
  }

  const withoutList = { CODEHANGAR_PRIVATE_TERMS: join(shadow, "missing-list.json") };
  assert(runAudit(["--require-private-terms"], candidate, shadow, undefined, withoutList).status !== 0,
    "a missing private-terms list was accepted");
  writeFileSync(join(shadow, "broken-list.json"), JSON.stringify({ terms: [] }), "utf8");
  assert(runAudit([], candidate, shadow, undefined, { CODEHANGAR_PRIVATE_TERMS: join(shadow, "broken-list.json") }).status !== 0,
    "an empty private-terms list was accepted");

  const safeHead = runGit(["rev-parse", "HEAD"], candidate).trim();
  const localScripts = join(candidate, "scripts");
  mkdirSync(localScripts);
  writeFileSync(join(localScripts, "publication-audit.mjs"),
    "import { writeFileSync } from 'node:fs'; writeFileSync('.shadow/audit-hit', 'yes');\n", "utf8");
  writeFileSync(join(localScripts, "secret-scan.mjs"),
    "import { existsSync, writeFileSync } from 'node:fs'; writeFileSync('.shadow/secret-hit', 'yes'); process.exit(existsSync('local-secret.txt') ? 1 : 0);\n", "utf8");
  const localLookingDestination = "Z:\\backup.git";
  const updateLine = `refs/heads/main ${safeHead} refs/heads/main ${"0".repeat(40)}\n`;
  const localBadRefs = runPublicationGuard(candidate, ".", localLookingDestination, "not a Git ref update\n");
  assert(localBadRefs.status !== 0 && localBadRefs.stderr.includes("ref update"),
    "a drive-shaped destination skipped ref validation");
  const localSafe = runPublicationGuard(candidate, ".", localLookingDestination, updateLine);
  assert(localSafe.status === 0 && existsSync(join(shadow, "audit-hit")) &&
    existsSync(join(shadow, "secret-hit")), "a drive-shaped destination did not run both publication checks");
  rmSync(join(shadow, "audit-hit"));
  rmSync(join(shadow, "secret-hit"));
  const localSecret = ["ghp", "_", "W".repeat(36)].join("");
  writeFileSync(join(candidate, "local-secret.txt"), `${localSecret}\n`, "utf8");
  const localBlocked = runPublicationGuard(candidate, ".", localLookingDestination, updateLine);
  assert(localBlocked.status !== 0 && localBlocked.stderr.includes("secret scan"),
    "a drive-shaped destination skipped the secret scan");
  assert(!localBlocked.stderr.includes(localSecret) && !localBlocked.stderr.includes(candidate),
    "local-destination failure leaked the credential or path");
  rmSync(join(candidate, "local-secret.txt"));
  assert(existsSync(join(shadow, "audit-hit")) && existsSync(join(shadow, "secret-hit")),
    "the local-destination failure did not run both checks");
  rmSync(localScripts, { recursive: true, force: true });

  runGit(["remote", "set-url", "--add", "--push", "origin", "https://github.com/jcomlabs/code-hangar.git"], candidate);
  runGit(["remote", "set-url", "--add", "--push", "origin", "https://attacker.invalid/jcomlabs/code-hangar.git"], candidate);
  const mixedPushUrls = runPublicationGuard(
    candidate,
    "origin",
    "https://github.com/jcomlabs/code-hangar.git",
    `refs/heads/main ${safeHead} refs/heads/main ${"0".repeat(40)}\n`,
  );
  assert(mixedPushUrls.status !== 0, "a public push URL mixed with an unproved push URL was accepted");
  assert(mixedPushUrls.stderr.includes("destination"), "mixed push URLs did not fail at destination classification");
  const unprovedAuthoritativeUrl = runPublicationGuard(
    candidate,
    "origin",
    "https://attacker.invalid/jcomlabs/code-hangar.git",
    `refs/heads/main ${safeHead} refs/heads/main ${"0".repeat(40)}\n`,
  );
  assert(unprovedAuthoritativeUrl.status !== 0, "an unproved authoritative hook URL was overridden by configured public URLs");
  assert(unprovedAuthoritativeUrl.stderr.includes("destination"), "the authoritative hook URL was not classified before scanning");
  runGit(["config", "--unset-all", "remote.origin.pushurl"], candidate);

  // No QA prose or conversation record is exempt, for any destination.
  for (const relativePath of [
    "docs/qa/beginner-usability-audit.md",
    "docs/qa/intelligence-release-resources.md",
    "docs/qa/search-fold-corpus.json",
    "PRIVATE_NOTES.md",
    "docs/private-notes.md",
  ]) {
    const privateArtifact = join(candidate, relativePath);
    mkdirSync(dirname(privateArtifact), { recursive: true });
    writeFileSync(privateArtifact, "Synthetic private engineering record.\n", "utf8");
    const rejected = runAudit([], candidate, shadow);
    assert(rejected.status !== 0 && rejected.stderr.includes("private-engineering-artifact"),
      "a private engineering record was exempted from the publication policy");
    rmSync(privateArtifact);
  }

  const originalHead = runGit(["rev-parse", "HEAD"], candidate).trim();
  const danglingPath = join(candidate, "docs", "qa", "raw-object-private.md");
  mkdirSync(dirname(danglingPath), { recursive: true });
  writeFileSync(danglingPath, "Benign body; the private path alone must block publication.\n", "utf8");
  runGit(["add", "docs/qa/raw-object-private.md"], candidate);
  runGit(["commit", "-m", "Unreferenced publication fixture"], candidate);
  const danglingCommit = runGit(["rev-parse", "HEAD"], candidate).trim();
  runGit(["reset", "--hard", originalHead], candidate);
  const rawPush = runAudit(["--public-history", "--pre-push-updates"], candidate, shadow, JSON.stringify([{
    localRef: "refs/heads/raw-object",
    localOid: danglingCommit,
    remoteRef: "refs/heads/main",
    remoteOid: "0".repeat(40),
  }]));
  assert(rawPush.status !== 0, "an unreferenced pushed commit bypassed publication history inspection");
  assert(rawPush.stderr.includes("private-engineering-artifact"), "the unreferenced pushed tree path was not inspected");
  assert(!rawPush.stderr.includes("raw-object-private"), "failure output leaked a path from an unreferenced pushed commit");

  const nestedTagPath = ["D:", "Clients", "HiddenClient", "tag-note"].join("\\");
  runGit(["tag", "-a", "inner-private", danglingCommit, "-m", nestedTagPath], candidate);
  const innerTag = runGit(["rev-parse", "refs/tags/inner-private"], candidate).trim();
  runGit(["tag", "-a", "outer-wrapper", innerTag, "-m", "Release wrapper"], candidate);
  const outerTag = runGit(["rev-parse", "refs/tags/outer-wrapper"], candidate).trim();
  runGit(["tag", "-d", "outer-wrapper", "inner-private"], candidate);
  const nestedTagPush = runAudit(["--public-history", "--pre-push-updates"], candidate, shadow, JSON.stringify([{
    localRef: "refs/tags/outer-wrapper",
    localOid: outerTag,
    remoteRef: "refs/tags/outer-wrapper",
    remoteOid: "0".repeat(40),
  }]));
  assert(nestedTagPush.status !== 0, "a nested annotated tag bypassed publication history inspection");
  assert(nestedTagPush.stderr.includes("unreviewed-absolute-path"), "the inner annotated-tag message was not inspected");
  assert(!nestedTagPush.stderr.includes("HiddenClient"), "failure output leaked an annotated-tag message");

  const privateQa = join(candidate, "docs", "qa", "private-owner-review.md");
  mkdirSync(dirname(privateQa), { recursive: true });
  const sensitiveMarker = ["C:", "Users", "NamedPerson", "private"].join("\\");
  writeFileSync(privateQa, `${sensitiveMarker}\n`, "utf8");
  const blocked = runAudit([], candidate, shadow);
  assert(blocked.status !== 0, "private QA artifact was not blocked");
  assert(blocked.stderr.includes("private-engineering-artifact: 1"), "private QA finding was not aggregated");
  assert(!blocked.stderr.includes("private-owner-review"), "failure output leaked a private filename");
  assert(!blocked.stderr.includes("NamedPerson"), "failure output leaked a Windows user path");

  initializeCandidate(redirectedCandidate);
  const boundaryExpectedHead = runGit(["rev-parse", "HEAD"], candidate).trim();
  const boundaryInjectedEnvironment = {
    GIT_DIR: join(redirectedCandidate, ".git"),
    GIT_WORK_TREE: redirectedCandidate,
    GIT_COMMON_DIR: join(redirectedCandidate, ".git"),
    GIT_INDEX_FILE: join(redirectedCandidate, ".git", "index"),
    GIT_CONFIG_COUNT: "1",
    GIT_CONFIG_KEY_0: "core.hooksPath",
    GIT_CONFIG_VALUE_0: join(redirectedCandidate, "hooks"),
    GIT_CONFIG_PARAMETERS: "'core.hooksPath=foreign'",
    GIT_CEILING_DIRECTORIES: candidate,
    GIT_NAMESPACE: "foreign",
    GIT_SHALLOW_FILE: join(redirectedCandidate, ".git", "shallow"),
    GIT_REPLACE_REF_BASE: "refs/foreign/",
    GIT_ATTR_NOSYSTEM: "1",
    GIT_SSH_COMMAND: "foreign-ssh-command",
    GIT_EXEC_PATH: join(redirectedCandidate, "exec"),
    GIT_OBJECT_DIRECTORY: join(redirectedCandidate, ".git", "objects"),
    GIT_ALTERNATE_OBJECT_DIRECTORIES: join(redirectedCandidate, ".git", "objects"),
  };
  const boundaryPreviousEnvironment = new Map(
    Object.keys(boundaryInjectedEnvironment).map((key) => [key, process.env[key]]),
  );
  try {
    Object.assign(process.env, boundaryInjectedEnvironment);
    assert(
      createLocalGitBoundary(candidate).run(["rev-parse", "HEAD"]).trim() === boundaryExpectedHead,
      "the shared local Git boundary followed inherited selectors into a decoy repository",
    );
  } finally {
    for (const [key, value] of boundaryPreviousEnvironment) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
  }
  const redirected = runAudit([], candidate, shadow, undefined, {
    GIT_DIR: join(redirectedCandidate, ".git"),
    GIT_WORK_TREE: redirectedCandidate,
    GIT_COMMON_DIR: join(redirectedCandidate, ".git"),
    GIT_INDEX_FILE: join(redirectedCandidate, ".git", "index"),
    GIT_CONFIG_COUNT: "1",
    GIT_CONFIG_KEY_0: "core.hooksPath",
    GIT_CONFIG_VALUE_0: join(redirectedCandidate, "hooks"),
    GIT_CONFIG_PARAMETERS: "'core.hooksPath=foreign'",
    GIT_CEILING_DIRECTORIES: candidate,
    GIT_NAMESPACE: "foreign",
    GIT_SHALLOW_FILE: join(redirectedCandidate, ".git", "shallow"),
    GIT_REPLACE_REF_BASE: "refs/foreign/",
    GIT_ATTR_NOSYSTEM: "1",
    GIT_SSH_COMMAND: "foreign-ssh-command",
    GIT_OBJECT_DIRECTORY: join(redirectedCandidate, ".git", "objects"),
    GIT_ALTERNATE_OBJECT_DIRECTORIES: join(redirectedCandidate, ".git", "objects"),
  });
  assert(redirected.status !== 0, "Git environment selectors redirected the publication audit to a safe decoy");
  assert(
    redirected.stderr.includes("private-engineering-artifact"),
    "the publication audit did not inspect the intended worktree after removing Git environment selectors",
  );
  assert(!redirected.stderr.includes(candidate), "Git environment failure output leaked the candidate path");

  initializeCandidate(historyCandidate);
  const historicalPrivate = join(historyCandidate, "docs", "qa", "removed-private-review.md");
  mkdirSync(dirname(historicalPrivate), { recursive: true });
  writeFileSync(historicalPrivate, "Benign historical body.\n", "utf8");
  runGit(["add", "docs/qa/removed-private-review.md"], historyCandidate);
  runGit(["commit", "-m", "Add private review fixture"], historyCandidate);
  runGit(["rm", "docs/qa/removed-private-review.md"], historyCandidate);
  runGit(["commit", "-m", "Remove private review fixture"], historyCandidate);
  const historicalUserPath = ["D:", "Users", "HistoricalPerson", "private"].join("\\");
  writeFileSync(join(historyCandidate, "removed-utf16-note.txt"), Buffer.from(`${historicalUserPath}\n`, "utf16le"));
  runGit(["add", "removed-utf16-note.txt"], historyCandidate);
  runGit(["commit", "-m", "Add UTF-16 privacy fixture"], historyCandidate);
  runGit(["rm", "removed-utf16-note.txt"], historyCandidate);
  runGit(["commit", "-m", "Remove UTF-16 privacy fixture"], historyCandidate);
  const historicalBlocked = runAudit(["--public-history"], historyCandidate, historyCandidate);
  assert(historicalBlocked.status !== 0, "a private path added and removed from reachable history was not blocked");
  assert(
    historicalBlocked.stderr.includes("private-engineering-artifact"),
    `reachable tree path policy was not applied:\n${historicalBlocked.stderr || historicalBlocked.stdout}`,
  );
  assert(historicalBlocked.stderr.includes("non-synthetic-user-path"), "deleted UTF-16 blob privacy was not inspected");
  assert(!historicalBlocked.stderr.includes("HistoricalPerson"), "history failure output leaked UTF-16 private content");
  assert(!historicalBlocked.stderr.includes("removed-private-review"), "history failure output leaked a private path");

  const missingToolEnvironment = { ...process.env };
  for (const key of Object.keys(missingToolEnvironment)) {
    if (key.toLowerCase() === "path") delete missingToolEnvironment[key];
  }
  missingToolEnvironment.PATH = "";
  const missingGit = spawnSync(process.execPath, [prePushGuard, "origin", "https://github.com/jcomlabs/code-hangar.git"], {
    cwd: candidate,
    encoding: "utf8",
    windowsHide: true,
    env: missingToolEnvironment,
  });
  assert(missingGit.status !== 0, "the publication guard accepted a public push without external Git");
  assert(!missingGit.stderr.includes(sourceRoot), "the publication guard leaked its source path on a missing-tool failure");
  assert(!missingGit.stderr.includes(candidate), "the publication guard leaked its candidate path on a missing-tool failure");
  assert(!/pre-push-publication-guard\.mjs:\d+/u.test(missingGit.stderr), "the publication guard leaked a JavaScript stack");

  const isolatedAudit = join(manifestFailureCandidate, "publication-audit.mjs");
  copyFileSync(audit, isolatedAudit);
  copyFileSync(join(sourceRoot, "scripts", "publication-remote-policy.mjs"),
    join(manifestFailureCandidate, "publication-remote-policy.mjs"));
  copyFileSync(join(sourceRoot, "scripts", "publication-text-views.mjs"),
    join(manifestFailureCandidate, "publication-text-views.mjs"));
  const missingManifest = spawnSync(process.execPath, [isolatedAudit, "--self-test"], {
    cwd: manifestFailureCandidate,
    encoding: "utf8",
    windowsHide: true,
  });
  assert(missingManifest.status !== 0, "publication audit accepted absent reviewed-content manifests");
  assert(!missingManifest.stderr.includes(manifestFailureCandidate), "missing-manifest failure leaked its local path");
  assert(!/publication-audit\.mjs:\d+/u.test(missingManifest.stderr), "missing-manifest failure leaked a JavaScript stack");

  runHookBoundarySelfTests(hookCandidate);

  console.log("Publication audit self-test passed: reachable and raw-pushed trees inspected, Git/Node injection blocked, hook tools canonicalized, and failure output redacted.");
} finally {
  rmSync(candidate, { recursive: true, force: true });
  rmSync(historyCandidate, { recursive: true, force: true });
  rmSync(manifestFailureCandidate, { recursive: true, force: true });
  rmSync(redirectedCandidate, { recursive: true, force: true });
  rmSync(hookCandidate, { recursive: true, force: true });
}

function initializeCandidate(directory) {
  runGit(["init"], directory);
  runGit(["config", "user.name", "JC-OM"], directory);
  runGit(["config", "user.email", "268269267+JigSawPT@users.noreply.github.com"], directory);
  runGit(["remote", "add", "origin", "https://github.com/jcomlabs/code-hangar.git"], directory);
  writeFileSync(join(directory, "README.md"), "# Safe public candidate\n", "utf8");
  runGit(["add", "README.md"], directory);
  runGit(["commit", "-m", "Initial public snapshot"], directory);
}

function runAudit(args, cwd, shadow, input = undefined, extraEnvironment = {}) {
  return spawnSync(process.execPath, [audit, ...args], {
    cwd,
    encoding: "utf8",
    windowsHide: true,
    input,
    env: { ...process.env, ...extraEnvironment, PATH: `${shadow}${delimiter}${process.env.PATH ?? ""}` },
  });
}

function runPublicationGuard(cwd, remoteName, remoteUrl, input) {
  return spawnSync(process.execPath, [prePushGuard, remoteName, remoteUrl], {
    cwd,
    encoding: "utf8",
    windowsHide: true,
    input,
    env: { ...process.env, CODEHANGAR_GIT_EXECUTABLE: git },
  });
}

function runHookBoundarySelfTests(directory) {
  initializeCandidate(directory);
  const hook = join(directory, ".git", "hooks", "pre-push");
  copyFileSync(versionedHook, hook);
  chmodSync(hook, 0o755);
  const scripts = join(directory, "scripts");
  mkdirSync(scripts);
  const guard = join(scripts, "pre-push-publication-guard.mjs");
  const forbiddenEnvironmentGuard = [
    "import { realpathSync, statSync } from 'node:fs';",
    "import { isAbsolute, resolve } from 'node:path';",
    "const keys = Object.keys(process.env).map((key) => key.toUpperCase());",
    "const injected = keys.some((key) => key.startsWith('GIT_') || key === 'NODE_OPTIONS' || key === 'NODE_PATH');",
    "const explicitGit = process.env.CODEHANGAR_GIT_EXECUTABLE ?? '';",
    "let validGit = false;",
    "try {",
    "  const canonicalGit = realpathSync(resolve(explicitGit));",
    "  validGit = isAbsolute(explicitGit) && statSync(canonicalGit).isFile();",
    "} catch {}",
    "process.exit(injected || !validGit ? 1 : 0);",
    "",
  ].join("\n");
  writeFileSync(guard, forbiddenEnvironmentGuard, "utf8");

  const bash = resolveBash(git, sourceRoot);
  const cleanEnvironment = { ...process.env };
  const baseline = runHook(bash, hook, directory, cleanEnvironment);
  assert(baseline.status === 0, `the canonical hook/tool baseline failed: ${redactedHookOutput(baseline)}`);

  const injectionEnvironment = {
    ...cleanEnvironment,
    GIT_DIR: join(directory, "decoy.git"),
    GIT_WORK_TREE: join(directory, "decoy-worktree"),
    GIT_COMMON_DIR: join(directory, "decoy.git"),
    GIT_INDEX_FILE: join(directory, "decoy-index"),
    GIT_EXEC_PATH: join(directory, "decoy-exec"),
    GIT_CONFIG_COUNT: "1",
    GIT_CONFIG_KEY_0: "alias.status",
    GIT_CONFIG_VALUE_0: "!exit 0",
    GIT_CONFIG_PARAMETERS: "'alias.status=!exit 0'",
    GIT_CEILING_DIRECTORIES: directory,
    GIT_NAMESPACE: "decoy",
    GIT_SHALLOW_FILE: join(directory, "decoy-shallow"),
    GIT_REPLACE_REF_BASE: "refs/decoy/",
    GIT_ATTR_NOSYSTEM: "1",
    GIT_SSH_COMMAND: "decoy-ssh",
    GIT_OBJECT_DIRECTORY: join(directory, "decoy-objects"),
    GIT_ALTERNATE_OBJECT_DIRECTORIES: join(directory, "decoy-alternates"),
    NODE_PATH: join(directory, "decoy-node-path"),
  };
  const injected = runHook(bash, hook, directory, injectionEnvironment);
  assert(injected.status === 0, "the hook retained a Git or Node injection environment variable");

  const preloadSentinel = join(directory, "preload-was-executed.txt");
  const preload = join(directory, "preload.cjs");
  writeFileSync(
    preload,
    `require("node:fs").writeFileSync(${JSON.stringify(preloadSentinel)}, "loaded");\n`,
    "utf8",
  );
  const preloadEnvironment = {
    ...cleanEnvironment,
    NODE_OPTIONS: `--require=${preload.replaceAll("\\", "/")}`,
  };
  const directPreload = spawnSync(process.execPath, [guard], {
    cwd: directory,
    encoding: "utf8",
    windowsHide: true,
    env: preloadEnvironment,
  });
  assert(existsSync(preloadSentinel), `the NODE_OPTIONS exploit fixture was not active: ${redactedHookOutput(directPreload)}`);
  rmSync(preloadSentinel, { force: true });
  const preloadBlocked = runHook(bash, hook, directory, preloadEnvironment);
  assert(preloadBlocked.status === 0, "the hook failed after removing NODE_OPTIONS");
  assert(!existsSync(preloadSentinel), "NODE_OPTIONS executed preload code across the hook boundary");

  const shadow = join(directory, ".shadow");
  mkdirSync(shadow);
  const fakeNode = join(shadow, "node");
  const fakeGit = join(shadow, "git");
  writeFileSync(fakeNode, "#!/bin/sh\nexit 0\n", "utf8");
  writeFileSync(fakeGit, "#!/bin/sh\nexit 0\n", "utf8");
  chmodSync(fakeNode, 0o755);
  chmodSync(fakeGit, 0o755);

  const nodeShadowEnvironment = withLeadingPath(cleanEnvironment, shadow);
  const repositoryNode = runHook(bash, hook, directory, nodeShadowEnvironment);
  assert(repositoryNode.status !== 0, "a Node executable inside the repository crossed the hook boundary");

  if (process.platform === "win32") {
    const caseVariant = toggleAsciiCase(shadow);
    assert(caseVariant !== shadow && existsSync(caseVariant), "the case-variant hook fixture was not addressable on Windows");
    const caseVariantNode = runHook(bash, hook, directory, withLeadingPath(cleanEnvironment, caseVariant));
    assert(caseVariantNode.status !== 0, "an NTFS case alias hid a repository-local Node executable from the hook");

    const shortVariant = windowsShortPath(shadow);
    if (shortVariant !== null) {
      const shortVariantNode = runHook(bash, hook, directory, withLeadingPath(cleanEnvironment, shortVariant));
      assert(shortVariantNode.status !== 0, "a short 8.3 folder name hid a repository-local Node executable from the hook");
    }

    const junction = `${directory}-junction`;
    try {
      symlinkSync(shadow, junction, "junction");
      const junctionNode = runHook(bash, hook, directory, withLeadingPath(cleanEnvironment, junction));
      assert(junctionNode.status !== 0, "a junction hid a repository-local Node executable from the hook");
    } finally {
      rmSync(junction, { force: true });
    }
  }

  rmSync(fakeNode, { force: true });
  const repositoryGit = runHook(bash, hook, directory, withLeadingPath(cleanEnvironment, shadow));
  assert(repositoryGit.status !== 0, "a Git executable inside the repository crossed the hook boundary");
  const failedOutput = `${repositoryNode.stdout ?? ""}${repositoryNode.stderr ?? ""}${repositoryGit.stdout ?? ""}${repositoryGit.stderr ?? ""}`;
  assert(!failedOutput.includes(directory), "the hook leaked a local path while rejecting an untrusted tool");
}

function runHook(bash, hook, cwd, environment) {
  const shadow = environment.CODEHANGAR_QA_SHADOW_PATH;
  const childEnvironment = { ...environment };
  delete childEnvironment.CODEHANGAR_QA_SHADOW_PATH;
  // Git Bash may prepend /mingw64/bin after Node supplies PATH. Set the test
  // prefix inside the already-started Bash process so the fake wins reliably.
  const command = process.platform === "win32"
    ? 'shadow="$(cygpath -u "$1")" || exit 95; PATH="$shadow:$PATH"; export PATH; exec "$2" "$3" "$4"'
    : 'PATH="$1:$PATH"; export PATH; exec "$2" "$3" "$4"';
  const args = shadow
    ? ["-c", command, "hook-test", shadow, hook, ".", "../local.git"]
    : [hook, ".", "../local.git"];
  return spawnSync(bash, args, {
    cwd,
    encoding: "utf8",
    windowsHide: true,
    env: childEnvironment,
  });
}

function withLeadingPath(environment, directory) {
  return { ...environment, PATH: `${directory}${delimiter}${environment.PATH ?? ""}`, CODEHANGAR_QA_SHADOW_PATH: directory };
}

// A folder answers to a second spelling: beside its long name Windows keeps an old
// short one, with a tilde and a digit in it. Git expands those short names and Node
// does not, so a text comparison once called a repository-local tool an outside tool.
// Ask Windows for the short spelling of this fixture so the hook is pinned against it.
// Returns null when the volume has short names switched off, when the spelling is the
// same, or when the shell is unavailable, because then there is nothing to pin.
function windowsShortPath(target) {
  const systemRoot = process.env.SystemRoot ?? process.env.SYSTEMROOT;
  if (!systemRoot) return null;
  try {
    const shell = realpathSync(join(systemRoot, "System32", "cmd.exe"));
    const printed = execFileSync(shell, ["/d", "/c", `for %I in ("${target}") do @echo %~sI`], {
      encoding: "utf8",
      windowsHide: true,
      windowsVerbatimArguments: true,
    }).trim();
    if (!printed || printed === target || !existsSync(printed)) return null;
    return printed;
  } catch {
    return null;
  }
}

function toggleAsciiCase(value) {
  const marker = "codehangar-publication-hook-";
  const index = value.toLowerCase().indexOf(marker);
  if (index < 0) return value;
  const character = value[index];
  const replacement = character === character.toLowerCase() ? character.toUpperCase() : character.toLowerCase();
  return `${value.slice(0, index)}${replacement}${value.slice(index + 1)}`;
}

function redactedHookOutput(result) {
  return `status=${String(result.status)} signal=${String(result.signal)} stdout-bytes=${String(result.stdout?.length ?? 0)} stderr-bytes=${String(result.stderr?.length ?? 0)}`;
}

function resolveBash(gitExecutable, rejectedRoot) {
  if (process.platform !== "win32") return resolveTool("bash", rejectedRoot);
  const installationRoot = dirname(dirname(realpathSync(gitExecutable)));
  for (const candidate of [
    join(installationRoot, "bin", "bash.exe"),
    join(installationRoot, "usr", "bin", "bash.exe"),
  ]) {
    try {
      const canonical = realpathSync(candidate);
      if (statSync(canonical).isFile()) return canonical;
    } catch {
      // Try the next standard Git for Windows location.
    }
  }
  throw new Error("Git Bash was not found beside the trusted Git executable");
}

function runGit(args, cwd) {
  return execFileSync(git, [
    "--no-pager",
    "--no-replace-objects",
    `--git-dir=${resolve(cwd, ".git")}`,
    `--work-tree=${resolve(cwd)}`,
    "-c", "core.fsmonitor=false",
    "-c", "core.untrackedCache=false",
    "-c", "submodule.recurse=false",
    ...args,
  ], {
    cwd,
    encoding: "utf8",
    windowsHide: true,
    stdio: "pipe",
    env: {
      ...sanitizedChildEnvironment(),
      GIT_NO_LAZY_FETCH: "1",
      GIT_NO_REPLACE_OBJECTS: "1",
      GIT_OPTIONAL_LOCKS: "0",
      GIT_PAGER: "cat",
      GIT_TERMINAL_PROMPT: "0",
      GIT_CONFIG_NOSYSTEM: "1",
      GIT_CONFIG_GLOBAL: process.platform === "win32" ? "NUL" : "/dev/null",
    },
  });
}

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

function resolveTool(name, rejectedRoot) {
  const pathKey = process.platform === "win32" ? Object.keys(process.env).find((key) => key.toLowerCase() === "path") : "PATH";
  const value = pathKey ? (process.env[pathKey] ?? "") : "";
  const names = process.platform === "win32" && !extname(name) ? [`${name}.exe`] : [name];
  for (const rawDirectory of value.split(delimiter)) {
    const directory = rawDirectory.trim().replace(/^"|"$/gu, "");
    if (!directory || !isAbsolute(directory)) continue;
    for (const candidateName of names) {
      const candidatePath = resolve(directory, candidateName);
      const rel = relative(resolve(rejectedRoot), candidatePath);
      if (rel === "" || (!rel.startsWith(`..${sep}`) && rel !== ".." && !isAbsolute(rel))) continue;
      try {
        execFileSync(candidatePath, ["--version"], {
          encoding: "utf8",
          windowsHide: true,
          stdio: "pipe",
          env: sanitizedChildEnvironment(),
        });
        return candidatePath;
      } catch {
        // Keep searching absolute PATH entries outside the repository.
      }
    }
  }
  throw new Error(`Trusted ${name} executable was not found outside the repository`);
}
