import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import {
  closeSync,
  existsSync,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  realpathSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { basename, delimiter, dirname, extname, isAbsolute, posix, relative, resolve, sep } from "node:path";
import { TextDecoder } from "node:util";
import { deflateSync } from "node:zlib";
import { canonicalPublicRepositoryUrl, expectedPublicRepository } from "./publication-remote-policy.mjs";
import { decodeHtmlEntities, decodePercentRuns, publicationTextViews } from "./publication-text-views.mjs";

let fatalReported = false;
function reportFatalAuditFailure() {
  if (fatalReported) return;
  fatalReported = true;
  console.error("Publication audit could not prove a safe result; diagnostic details are intentionally suppressed.");
  process.exitCode = 2;
}
process.on("uncaughtException", reportFatalAuditFailure);
process.on("unhandledRejection", reportFatalAuditFailure);

let reviewedBinaryDigests;
let reviewedAbsolutePathDigests;
try {
  const [binaryManifest, pathManifest] = await Promise.all([
    import("./publication-reviewed-binary-digests.mjs"),
    import("./publication-reviewed-path-digests.mjs"),
  ]);
  reviewedBinaryDigests = binaryManifest.reviewedBinaryDigests;
  reviewedAbsolutePathDigests = pathManifest.reviewedAbsolutePathDigests;
  if (!(reviewedBinaryDigests instanceof Map) || !(reviewedAbsolutePathDigests instanceof Set) ||
      [...reviewedBinaryDigests].some(([path, digest]) => typeof path !== "string" || !/^[0-9a-f]{64}$/u.test(digest)) ||
      [...reviewedAbsolutePathDigests].some((digest) => !/^[0-9a-f]{64}$/u.test(digest))) {
    throw new Error("invalid reviewed-content manifest");
  }
} catch {
  console.error("Publication audit could not load its reviewed-content manifests; local details are intentionally suppressed.");
  process.exit(2);
}

const argv = process.argv.slice(2);
const parsedArguments = parseArguments(argv);
const candidateMode = argv.includes("--candidate");
const candidateSelectionMode = argv.includes("--candidate-selection");
const contentHistoryMode = argv.includes("--content-history");
const enforcePublicHistory = candidateMode || contentHistoryMode || argv.includes("--public-history");
const prePushUpdatesMode = argv.includes("--pre-push-updates");
const expectedRepository = expectedPublicRepository;
const approvedAuthor = "JC-OM";
const approvedEmail = "268269267+JigSawPT@users.noreply.github.com";
const approvedAutomationIdentities = new Set([
  "dependabot[bot]\u000049699333+dependabot[bot]@users.noreply.github.com",
  "github-actions[bot]\u000041898282+github-actions[bot]@users.noreply.github.com",
  "GitHub\u0000noreply@github.com",
]);
const expectedSourceTree = parsedArguments.get("--source-tree") ?? process.env.CODEHANGAR_PUBLICATION_SOURCE_TREE ?? null;
const evidenceDirectory = parsedArguments.get("--evidence-dir") ?? null;
const evidenceArgumentPresent = parsedArguments.has("--evidence-dir");
const publicationEvidenceSchema = "codehangar/publication-audit-evidence/1";
const publicationCandidateTestId = "AUTO-06/candidate-publication-audit";
const placeholderUsers = new Set([
  "...",
  "demo",
  "me",
  "name",
  "namedperson",
  "person",
  "sample-user",
  "sample-person",
  // The 8.3 short name Windows gives the placeholder above (alias tests need both forms).
  "sample~1",
  "someone",
  "test",
  "u",
  "user",
  "wdagutilityaccount",
  "x",
]);
const generatedPath = /(^|\/)(?:target|dist|build|node_modules|\.venv|__pycache__|\.pytest_cache|release-assets)(?:\/|$)/iu;
const releaseBinary = /\.(?:7z|dll|exe|gz|msi|pdb|tar|zip)$/iu;
const historicalBinaryAsset = /\.(?:bin|bmp|dat|gif|icns|ico|jpe?g|pdf|png|ttf|wasm|webp|woff2?)$/iu;
const emailAddress = /(?<![A-Z0-9._%+\/-])(?:"[A-Z0-9.!#$%&'*+/=?^_`{|}~-]{1,64}"|[A-Z0-9][A-Z0-9._%+-]{0,63})@(?:\[[^\]\r\n]{1,255}\]|(?:[A-Z0-9](?:[A-Z0-9-]{0,62}[A-Z0-9])?\.)+[A-Z]{2,63}|[A-Z0-9](?:[A-Z0-9-]{0,62}[A-Z0-9])?)(?![A-Z0-9.:-])/giu;
const publicEmailDomains = new Set([
  "github.com",
  "users.noreply.github.com",
  "example.com",
  "example.invalid",
  "example.test",
  "example.enabled",
  // Tauri's conventional icon filename `128x128@2x.png` is path syntax.
  "2x.png",
]);
const reviewedSyntheticEmailAddresses = new Set([
  "127.0.0.1@evil.com",
  "evil.com@127",
  "git@host",
  "git@github",
  "hunter2pass@db.example.invalid",
  "name@host",
  "n@exit",
  "n@start",
  "pass@jev.example.com",
  "password@host",
  "plugin@example",
  "random@bytes",
  "selftest@invalid",
  "user@host",
  "user@jev.example.com",
  "y@v1",
]);
const windowsUserPath = /\b[A-Z]:[\\/]Users[\\/]([^\\/\s"']+)/giu;
const uncUserPath = /\\\\[^\\/\s]+[\\/]Users[\\/]([^\\/\s"']+)/giu;
const wslUserPath = /\/mnt\/[a-z]\/Users\/([^/\s"']+)/giu;
const posixUserPath = /(?:^|[\s"'(])\/(?:home|Users)\/([^/\s"']+)/gimu;
const windowsAbsolutePath = /\b[A-Z]:(?:\\+|\/)[^\t\r\n"'<>|?*\u0000-\u001f)\]}]+/giu;
const uncAbsolutePath = /(?<![A-Z0-9_.:\\])\\{2,}(?![?.]\\)[^\\/\s"'<>|?*\u0000-\u001f]+(?:\\+|\/)[^\t\r\n"'<>|?*\u0000-\u001f)\]}]+/giu;
const forwardUncAbsolutePath = /(?<![A-Z0-9_.:\/])\/{2,}(?![?.]\/)[^\\/\s"'<>|?*\u0000-\u001f]+(?:\/+|\\+)[^\t\r\n"'<>|?*\u0000-\u001f)\]}]+/giu;
const windowsRootRelativePath = /(?<![A-Z0-9_.:\\/])\\(?![\\?.]|[abfnrtv0](?:\\|\/)|u[0-9a-f]{4}|x[0-9a-f]{2})[^\\/\s"'<>|?*\u0000-\u001f]+(?:\\+|\/)[^\t\r\n"'<>|?*\u0000-\u001f)\]}]+/giu;
const environmentAbsolutePath = /%[A-Z][A-Z0-9_]*%(?:\\+|\/)[^\t\r\n"'<>|?*\u0000-\u001f)\]}]+/giu;
const posixAbsolutePath = /(?:^|[\s"'(=])((?:\/(?:home|Users|root|private|Volumes|srv|opt|etc|data|workspace|tmp|var\/(?:lib|log|tmp)|mnt\/[a-z])\/)[^\t\r\n"'<>\u0000-\u001f)\]}]+)/gimu;
const staleRepository = /github\.com[:\\/]JigSawPT[\\/]CodeHangar(?:\.git)?\b/iu;
const markdownImageInlineDestination = /(?<![A-Z0-9_])!\[(?:\\[^\r\n]|[^\]\\])*\]\(\s*(?:<([^>\r\n]+)>|([^\s)\r\n]+))/giu;
const markdownInlineDestination = new RegExp(
  markdownImageInlineDestination.source
    .replace("[A-Z0-9_]", "[A-Z0-9_!]")
    .replace("])!", "])"),
  markdownImageInlineDestination.flags,
);
const markdownImageReferenceUse = /(?<![A-Z0-9_])!\[([^\]]*)\]\[([^\]]*)\]/giu;
const markdownImageShortcutUse = /(?<![A-Z0-9_])!\[([^\]]+)\](?![ \t]*(?:\(|\[))/giu;
const markdownReferenceDefinition = /^[ \t]{0,3}\[([^\]]+)\]:[ \t]*(?:<([^>\r\n]+)>|([^\s>\r\n]+))/gimu;
const htmlResourceAttribute = /<(?:(?:[a-z][\w.-]*):)?(?:audio|base|embed|feimage|iframe|image|img|input|link|object|script|source|track|use|video)\b[^>]*\b(?:data|href|poster|src|srcset|xlink:href)\s*=\s*(?:"([^"]+)"|'([^']+)'|([^\s"'=<>`]+))/giu;
const htmlMetaRefresh = /<meta\b[^>]*\bhttp-equiv\s*=\s*(?:"refresh"|'refresh'|refresh)[^>]*\bcontent\s*=\s*(?:"([^"]+)"|'([^']+)'|([^\s"'=<>`]+))/giu;
const remoteCssResource = /(?:(?<![A-Z0-9_.])url\(\s*(?:"([^"]+)"|'([^']+)'|([^\s"')]+))|@import\s+(?:(?<![A-Z0-9_.])url\(\s*)?(?:"([^"]+)"|'([^']+)'|([^\s"');]+)))/giu;
// Private engineering records never enter any publication candidate.
const privateEngineeringFiles = new Set([
  "FIRST_AGENT_PROMPT.md",
  "apps/desktop/.build-agent3.log",
  "docs/roadmap_finishers.md",
  "docs/v1_fatal_readiness.md",
  "docs/voice-and-terms.md",
  "scripts/evaluate-decision-alternatives.py",
  "scripts/evaluate-jev-reference.py",
  "scripts/summarize-decision-alternatives.py",
  "scripts/summarize-jev-reference.py",
]);
// Publication is constructed only from a clean commit. Production files that
// were reviewed while untracked must be committed before this gate can pass.
const approvedCandidateUntracked = new Set();
const requiredCandidateFiles = new Set([
  ".github/workflows/ci.yml",
  ".githooks/pre-push",
  ".gitignore",
  "Cargo.lock",
  "Cargo.toml",
  "apps/desktop/src/__tests__/release-resources-doc.test.ts",
  "apps/desktop/src/__tests__/search-fold-parity.test.ts",
  "crates/hangar-nav/src/lib.rs",
  "fixtures/search/fold-corpus.json",
  "package-lock.json",
  "package.json",
  "scripts/check-no-forbidden-code.mjs",
  "scripts/check-no-outbound-deps.mjs",
  "scripts/local-ci.ps1",
  "scripts/pre-push-publication-guard.mjs",
  "scripts/publication-audit-self-test.mjs",
  "scripts/publication-audit.mjs",
  "scripts/publication-reviewed-binary-digests.mjs",
  "scripts/publication-reviewed-path-digests.mjs",
  "scripts/secret-scan-self-test.mjs",
  "scripts/secret-scan.mjs",
]);
const expectedCandidateFileCount = 875;
const expectedCandidatePathDigest = "168b2c038a46212171b886357ac70c41e290b9fe46c3ac2c075397c2dda204f1";
const expectedSourceTrackedCount = 876;
const expectedSourcePrivateCount = 1;
const ignoredGeneratedCandidatePath = /(^|\/)(?:target|dist|build|node_modules|\.venv|__pycache__|\.pytest_cache|release-assets|gen)(?:\/|$)/iu;
const ignoredPackagingOutputPath = /^apps\/desktop\/src-tauri\/(?:binaries|\.local)\//u;
const ignoredPublicSourcePath = /^(?:\.github|\.githooks|apps|crates|docs\/assets|fixtures|scripts)\//u;
const publicBinaryAssets = new Set(reviewedBinaryDigests.keys());
const objectId = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/iu;
// Keep retired publication markers out of the public source itself. The audit
// compares normalized token spans against irreversible digests so it can still
// prevent their accidental reintroduction in content, history or pathnames.
const retiredCampaignDigests = new Set([
  "1fce355b00c34ccbfdfe9c93f8c601a4259256e690541f0ef3e315912d0ef79b",
  "b6cabf7667c3182fccee80eb25a4dc8429f9d05b6396fced383069a489124364",
  "6e8bdb86dabcec3aaca9e0129824c8ede6969547a0cb397293dd3e12ce0373da",
  "78d2225c6d5432bc0f04f33413ad30435acf635ef8d60876d15bb39ef9f6c448",
  "264a8051542fb4e667df3a8668261207445c1251fd4e71da4498a09fb0869f79",
  "73dcd40b63cf15925a5661d36a40efc654133b045b155efee08d7b0debf26738",
  "9d434a9c2f6f67a627a55eb4ea05abac9a4142c8187761b5feacd2f13932e0d8",
  "10e2255a17ecc93277a31242a136307c30bca72b8776ca2d6563d4725e611eeb",
]);
const retiredCampaignLengths = new Set([6, 7, 10, 17, 28]);
// Private handles are digests so the audit does not publish the identifiers it
// is meant to keep out of a clean public tree.
const privateIdentifierDigests = new Set([
  "8118e24360872351d282bcb497e7edc0434ddae977af054bfeeb47f119abf51d",
  "0aa74c15632109b76ed59d1ce3a71b355dc3fdbfc991063f31f1ec68e9140fc6",
  "f413fc56527661296922d09f9fb09223e4437b79fc1ed49f147d81f0d3aa1ba8",
]);
const markerToken = /[a-z0-9]+(?:[-_][a-z0-9]+)*/giu;

const findings = [];
const root = resolve(process.cwd());
const gitExecutable = process.env.CODEHANGAR_GIT_EXECUTABLE
  ? validateExternalTool(process.env.CODEHANGAR_GIT_EXECUTABLE, root, "Git")
  : resolveTool("git", root);
const utf8Decoder = new TextDecoder("utf-8", { fatal: true });

if (argv.includes("--self-test")) {
  if (argv.length !== 1) throw new Error("--self-test accepts no other arguments.");
  runSelfTests();
  console.log("Publication audit self-tests passed.");
  process.exit(0);
}

if (prePushUpdatesMode && (candidateMode || !argv.includes("--public-history"))) {
  throw new Error("--pre-push-updates requires --public-history and cannot be combined with --candidate.");
}
const pushedUpdates = prePushUpdatesMode ? readPrePushUpdates() : [];

assertCandidateEvidenceRequest(candidateMode, evidenceArgumentPresent, evidenceDirectory);

let selectionSnapshot = null;
let tracked;
if (candidateSelectionMode) {
  selectionSnapshot = collectCandidateSelection();
  tracked = selectionSnapshot.selected;
  for (const violation of candidateSelectionViolations(selectionSnapshot)) add(violation, "candidate selection");
} else {
  tracked = git(["ls-files", "--cached", "--others", "--exclude-standard", "-z"])
    .split("\0")
    .filter(Boolean)
    .map(normalizeGitPath);
}
let textFiles = 0;
const markdownCandidateIndex = candidateSelectionMode || candidateMode
  ? candidatePathIndex(tracked)
  : null;

for (const file of tracked) {
  inspectPublicationPath(file, "tracked pathname", false);
  const absolute = resolve(root, file);
  const inside = relative(root, absolute);
  if (inside === ".." || inside.startsWith(`..${sep}`) || isAbsolute(inside)) {
    add("path-outside-repository", file);
    continue;
  }
  if (!existsSync(absolute)) continue;
  const info = lstatSync(absolute);
  if (info.isSymbolicLink()) {
    add("symlink-artifact", file);
    continue;
  }
  if (info.isDirectory()) continue;
  if (info.size > 10 * 1024 * 1024) {
    add("oversized-binary-asset", file);
    if (!publicBinaryAssets.has(file)) add("unapproved-binary-asset", file);
    continue;
  }
  const bytes = readFileSync(absolute);
  const reviewedBinaryPath = reviewedBinaryDigests.has(file);
  const binaryAssetPath = reviewedBinaryPath || historicalBinaryAsset.test(file);
  if (reviewedBinaryPath && !isReviewedBinary(file, bytes)) add("unreviewed-binary-content", file);
  if (!reviewedBinaryPath && historicalBinaryAsset.test(file)) add("unapproved-binary-asset", file);
  if (binaryAssetPath) {
    if (bytes.byteLength > 5 * 1024 * 1024) add("oversized-binary-asset", file);
    inspectText(extractBinaryText(bytes), `${file} binary strings`, true);
    continue;
  }
  const decoded = decodeUtf8Text(bytes);
  if (decoded === null) {
    if (!reviewedBinaryPath) add("unapproved-binary-asset", file);
    if (bytes.byteLength > 5 * 1024 * 1024) add("oversized-binary-asset", file);
    inspectText(extractBinaryText(bytes), `${file} binary strings`, true);
    continue;
  }
  textFiles += 1;
  inspectText(decoded, file);
  if (markdownCandidateIndex && /\.mdx?$/iu.test(file)) {
    for (const violation of markdownLocalReferenceViolations(file, decoded, markdownCandidateIndex)) {
      add(violation, file);
    }
  }
}

let metadata = [];
let candidateSnapshot = null;
if (enforcePublicHistory) {
  if (gitMaybe(["rev-parse", "--is-shallow-repository"]).trim() !== "false") {
    add("shallow-or-unproved-repository", "Git metadata");
  }
  if (gitMaybe(["config", "--local", "--get-regexp", "^extensions\\.partialclone$"]).trim() ||
      gitMaybe(["config", "--local", "--get-regexp", "^remote\\..*\\.promisor$"]).trim()) {
    add("partial-or-promisor-repository", "Git metadata");
  }
  const replacementRefs = lines(gitMaybe(["for-each-ref", "--format=%(refname)", "refs/replace"]));
  if (replacementRefs.length > 0) add("git-replacement-history-present", "Git metadata");
  const graftsPath = gitMaybe(["rev-parse", "--git-path", "info/grafts"]).trim();
  if (graftsPath && existsSync(graftsPath)) add("git-grafts-present", "Git metadata");

  const remote = normalizeRepositoryUrl(gitMaybe(["remote", "get-url", "origin"]).trim());
  if (remote !== expectedRepository) add("unexpected-origin", "origin");

  for (const update of pushedUpdates) {
    inspectText(`${update.localRef}\n${update.remoteRef}`, "pre-push refs");
  }
  const pushedRevisions = collectPushedRevisions(pushedUpdates);
  const historyRevisions = ["--all", ...pushedRevisions];

  metadata = readCommitMetadata(historyRevisions);
    if (contentHistoryMode) {
      for (const commit of metadata) {
        if (!publicContributorIdentity(commit.authorName, commit.authorEmail)) add("non-public-commit-email", "Git author metadata");
        if (!publicContributorIdentity(commit.committerName, commit.committerEmail)) add("non-public-commit-email", "Git committer metadata");
      }
    } else if (!candidateMode) {
      for (const commit of metadata) {
      if (!approvedPublicIdentity(commit.authorName, commit.authorEmail)) {
        add("unapproved-public-author", commit.hash.slice(0, 12));
      }
      if (!approvedPublicIdentity(commit.committerName, commit.committerEmail)) {
        add("unapproved-public-committer", commit.hash.slice(0, 12));
      }
    }
  }

  // Scan raw commit/tag objects, every historical tree pathname and every
  // historical blob below. A `git log --text -p` pass would decode compressed
  // binary deltas as text and create random email/path false positives while
  // adding no coverage beyond those object-level scans.
  inspectRawCommitObjects(historyRevisions);
  const historicalBlobPaths = inspectHistoricalTrees(historyRevisions);
  await inspectHistoricalBlobs(historyRevisions, historicalBlobPaths);
  const messages = git(["log", "--format=%B", ...historyRevisions]);
  inspectText(messages, "Git history messages");
  const refs = git(["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes", "refs/tags"]);
  inspectText(refs, "Git refs");
}

if (candidateMode) {
  for (const violation of candidateFileSetViolations(tracked)) add(violation, "candidate file set");
  const ignored = git(["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"])
    .split("\0")
    .filter(Boolean);
  if (ignored.length > 0) add("ignored-artifact-inside-candidate", "candidate file set");
  candidateSnapshot = collectCandidateSnapshot(metadata, expectedSourceTree);
  for (const violation of candidateTopologyViolations(candidateSnapshot)) add(violation.kind, violation.surface);
}

if (findings.length > 0) {
  console.error("Publication audit failed; sensitive values, paths and commit identities are intentionally not printed:");
  const counts = new Map();
  for (const finding of findings) counts.set(finding.kind, (counts.get(finding.kind) ?? 0) + 1);
  for (const [kind, count] of [...counts].sort(([left], [right]) => left.localeCompare(right))) {
    console.error(`- ${kind}: ${count}`);
  }
  process.exitCode = 1;
} else {
  if (evidenceArgumentPresent) {
    // Re-snapshot immediately before proof creation so a candidate that drifted
    // after the content/history scan fails closed without emitting evidence.
    const proofSnapshot = collectCandidateSnapshot(readCommitMetadata(), expectedSourceTree);
    const evidence = createCandidateEvidence(proofSnapshot, {
      completedAtUtc: canonicalUtcTimestamp(),
      trackedFileCount: tracked.length,
      textFileCount: textFiles,
    });
    const written = writeCandidateEvidence(evidenceDirectory, evidence);
    console.log(`Private publication-candidate evidence: ${written.path}`);
    console.log(`Publication-candidate evidence SHA-256: ${written.sha256}`);
  }
  const scope = candidateMode
    ? "worktree, complete reachable history, and strict one-root candidate topology"
    : candidateSelectionMode
      ? "the exact reviewed publication selection"
    : enforcePublicHistory
      ? contentHistoryMode
        ? "worktree and complete reachable history (content/privacy policy)"
        : "worktree and complete reachable history"
      : "worktree";
  console.log(`Publication audit passed: ${tracked.length} files (${textFiles} text) checked across ${scope}.`);
}

function createCandidateEvidence(snapshot, coverage) {
  if (!snapshot || candidateTopologyViolations(snapshot).length !== 0) {
    throw new Error("Refusing to create publication-candidate evidence without a fully valid candidate snapshot.");
  }
  if (!Number.isInteger(coverage.trackedFileCount) || coverage.trackedFileCount <= 0 ||
      !Number.isInteger(coverage.textFileCount) || coverage.textFileCount <= 0 ||
      coverage.textFileCount > coverage.trackedFileCount) {
    throw new Error("Refusing to create publication-candidate evidence with invalid scan coverage counts.");
  }
  const [remote] = snapshot.remotes;
  const [commit] = snapshot.metadata;
  return {
    schemaVersion: 1,
    documentType: publicationEvidenceSchema,
    version: "0.1.3",
    status: "PASS",
    completedAtUtc: coverage.completedAtUtc,
    source: {
      gitCommit: snapshot.head,
      gitTree: snapshot.headTree.toLowerCase(),
      sourceTreeDirty: false,
    },
    invocation: {
      candidate: true,
      publicHistory: true,
      sourceTree: snapshot.expectedSourceTree.toLowerCase(),
    },
    topology: {
      shallow: false,
      headBranch: "main",
      commitCount: snapshot.commits.length,
      rootCount: snapshot.roots.length,
      localHeadCount: snapshot.localHeads.length,
      tagCount: snapshot.tags.length,
      remoteCount: snapshot.remotes.length,
      remoteName: remote.name,
      fetchUrl: normalizeRepositoryUrl(remote.fetchUrls[0]),
      pushUrl: normalizeRepositoryUrl(remote.pushUrls[0]),
      author: { name: commit.authorName, email: commit.authorEmail },
      committer: { name: commit.committerName, email: commit.committerEmail },
    },
    coverage: {
      trackedFileCount: coverage.trackedFileCount,
      textFileCount: coverage.textFileCount,
      pathnamesInspected: true,
      worktreeContentInspected: true,
      historyInspected: true,
      historyMessagesInspected: true,
      refsInspected: true,
    },
    testIds: [publicationCandidateTestId],
  };
}

function assertCandidateEvidenceRequest(candidate, requested, directory) {
  if (!requested) return;
  if (!candidate) {
    throw new Error("--evidence-dir is accepted only with --candidate; worktree/history audits cannot issue candidate evidence.");
  }
  if (typeof directory !== "string" || directory.trim() === "") {
    throw new Error("--evidence-dir requires a non-empty directory value.");
  }
}

function canonicalUtcTimestamp(date = new Date()) {
  return date.toISOString().replace(/\.(\d{3})Z$/u, (_match, milliseconds) => `.${milliseconds}0000Z`);
}

function writeCandidateEvidence(requestedDirectory, evidence) {
  const allowedRoot = resolve(root, ".local", "acceptance", "v0.1.3", "publication-audit");
  const requested = isAbsolute(requestedDirectory) ? resolve(requestedDirectory) : resolve(root, requestedDirectory);
  const runName = basename(requested);
  if (dirname(requested).toLowerCase() !== allowedRoot.toLowerCase() ||
      !/^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/u.test(runName)) {
    throw new Error("--evidence-dir must be one new direct child of .local/acceptance/v0.1.3/publication-audit.");
  }

  ensurePlainDirectoryChain(root, allowedRoot);
  if (existsSync(requested)) throw new Error("Publication-candidate evidence directory already exists; refusing overwrite.");
  mkdirSync(requested);
  if (lstatSync(requested).isSymbolicLink()) throw new Error("Publication-candidate evidence directory is a link.");

  const output = resolve(requested, "PUBLICATION-AUDIT.private.json");
  const json = `${JSON.stringify(evidence, null, 2)}\n`;
  const descriptor = openSync(output, "wx", 0o600);
  try {
    writeFileSync(descriptor, json, { encoding: "utf8" });
    fsyncSync(descriptor);
  } finally {
    closeSync(descriptor);
  }
  return {
    path: relative(root, output).replaceAll("\\", "/"),
    sha256: createHash("sha256").update(json).digest("hex"),
  };
}

function ensurePlainDirectoryChain(base, target) {
  const suffix = relative(base, target);
  if (!suffix || suffix === ".." || suffix.startsWith(`..${sep}`) || isAbsolute(suffix)) {
    throw new Error("Publication evidence root escaped the repository.");
  }
  let current = base;
  for (const segment of suffix.split(sep)) {
    current = resolve(current, segment);
    if (!existsSync(current)) mkdirSync(current);
    const info = lstatSync(current);
    if (!info.isDirectory() || info.isSymbolicLink()) {
      throw new Error("Publication evidence path contains a non-directory or link.");
    }
  }
}

function collectCandidateSelection() {
  const status = git(["status", "--porcelain=v1", "--untracked-files=all"]);
  const head = gitMaybe(["rev-parse", "--verify", "HEAD"]).trim().toLowerCase();
  const headTree = gitMaybe(["rev-parse", "--verify", "HEAD^{tree}"]).trim().toLowerCase();
  const cached = git(["ls-files", "--cached", "-z"])
    .split("\0")
    .filter(Boolean)
    .map(normalizeGitPath);
  const untracked = git(["ls-files", "--others", "--exclude-standard", "-z"])
    .split("\0")
    .filter(Boolean)
    .map(normalizeGitPath);
  const ignored = git(["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"])
    .split("\0")
    .filter(Boolean)
    .map(normalizeGitPath);
  const excluded = cached.filter(isPrivateCandidatePath);
  const selected = [...cached.filter((path) => !isPrivateCandidatePath(path)), ...untracked];
  selected.sort();
  return {
    cached,
    clean: status.trim().length === 0,
    excluded,
    head,
    headTree,
    ignored,
    indexMatchesHead: objectId.test(head) && gitSucceeds(["diff", "--cached", "--quiet", head, "--"]),
    selected,
    untracked,
    worktreeMatchesIndex: gitSucceeds(["diff", "--quiet", "--"]),
  };
}

function candidateSelectionViolations(snapshot) {
  const violations = [];
  if (!snapshot.clean) violations.push("source-worktree-is-not-clean");
  if (!objectId.test(snapshot.head)) violations.push("missing-or-invalid-source-head");
  if (!objectId.test(snapshot.headTree)) violations.push("missing-or-invalid-source-head-tree");
  if (!snapshot.indexMatchesHead) violations.push("source-index-does-not-match-head");
  if (!snapshot.worktreeMatchesIndex) violations.push("source-worktree-does-not-match-index");
  if (snapshot.cached.length !== expectedSourceTrackedCount) violations.push("reviewed-source-tracked-count-drifted");
  if (snapshot.excluded.length !== expectedSourcePrivateCount) violations.push("reviewed-private-selection-count-drifted");
  if (!sameStringSet(snapshot.untracked, approvedCandidateUntracked)) {
    violations.push("unexpected-untracked-candidate-input");
  }
  if (snapshot.ignored.some((path) =>
    ignoredPublicSourcePath.test(path) && !ignoredGeneratedCandidatePath.test(path) && !ignoredPackagingOutputPath.test(path) && !isPrivateCandidatePath(path))) {
    violations.push("ignored-file-under-public-source-tree");
  }
  return [...violations, ...candidateFileSetViolations(snapshot.selected)];
}

function candidateFileSetViolations(files) {
  const violations = [];
  const normalized = files.map(normalizeGitPath);
  const exact = new Set(normalized);
  if (exact.size !== normalized.length) violations.push("duplicate-candidate-path");

  const portable = new Set();
  for (const path of normalized) {
    if (!path || path.startsWith("/") || path.includes("\\") ||
        path.split("/").some((segment) => !segment || segment === "." || segment === "..") ||
        /[\u0000-\u001f\u007f]/u.test(path) || path.toLowerCase() === ".git" ||
        path.toLowerCase().startsWith(".git/")) {
      violations.push("non-portable-candidate-path");
      continue;
    }
    const key = path.normalize("NFC").toLowerCase();
    if (portable.has(key)) violations.push("ambiguous-candidate-path");
    portable.add(key);
  }

  if (normalized.length !== expectedCandidateFileCount) violations.push("unexpected-candidate-file-count");
  if (candidatePathDigest(normalized) !== expectedCandidatePathDigest) {
    violations.push("unexpected-candidate-path-set");
  }
  if ([...requiredCandidateFiles].some((path) => !exact.has(path))) {
    violations.push("required-build-or-test-input-missing");
  }
  return [...new Set(violations)];
}

function candidatePathDigest(files) {
  const canonical = files
    .map((path) => Buffer.from(path, "utf8").toString("base64"))
    .sort()
    .join("\n");
  return createHash("sha256").update(`${canonical}\n`).digest("hex");
}

function candidatePathIndex(files) {
  const selectedFiles = new Set(files.map(normalizeGitPath));
  const selectedDirectories = new Set();
  for (const file of selectedFiles) {
    let directory = posix.dirname(file);
    while (directory && directory !== "." && directory !== "/") {
      selectedDirectories.add(directory);
      const parent = posix.dirname(directory);
      if (parent === directory) break;
      directory = parent;
    }
  }
  return { selectedDirectories, selectedFiles };
}

function markdownLocalReferenceViolations(sourcePath, markdown, index) {
  const violations = [];
  const text = markdownOutsideCode(markdown);
  const destinations = [];
  for (const match of text.matchAll(markdownInlineDestination)) {
    destinations.push(match[1] || match[2] || "");
  }
  markdownInlineDestination.lastIndex = 0;
  for (const match of text.matchAll(markdownReferenceDefinition)) {
    destinations.push(match[2] || match[3] || "");
  }
  markdownReferenceDefinition.lastIndex = 0;

  for (const destination of destinations) {
    const target = resolveMarkdownLocalTarget(sourcePath, destination);
    if (target === null) continue;
    if (target === false ||
        (!index.selectedFiles.has(target) && !index.selectedDirectories.has(target))) {
      violations.push("unavailable-local-markdown-reference");
    }
  }
  return violations;
}

function markdownOutsideCode(markdown) {
  let fence = null;
  const visible = [];
  for (const line of String(markdown).split(/\r?\n/u)) {
    const marker = /^[ \t]{0,3}(`{3,}|~{3,})/u.exec(line)?.[1] ?? null;
    if (marker) {
      if (fence === null) fence = marker[0];
      else if (fence === marker[0]) fence = null;
      visible.push("");
      continue;
    }
    if (fence !== null) {
      visible.push("");
      continue;
    }
    visible.push(markdownWithoutInlineCode(line));
  }
  return visible.join("\n");
}

function markdownWithoutInlineCode(line) {
  let delimiter = 0;
  let visible = "";
  for (let index = 0; index < line.length;) {
    if (line[index] !== "`") {
      if (delimiter === 0) visible += line[index];
      index += 1;
      continue;
    }
    let end = index + 1;
    while (end < line.length && line[end] === "`") end += 1;
    const width = end - index;
    if (delimiter === 0) delimiter = width;
    else if (delimiter === width) delimiter = 0;
    index = end;
  }
  return visible;
}

function resolveMarkdownLocalTarget(sourcePath, rawDestination) {
  let value = normalizeMarkdownResourceValue(rawDestination).trim();
  if (!value || value.startsWith("#") || value.startsWith("//") ||
      /^[A-Z][A-Z0-9+.-]*:/iu.test(value)) {
    return null;
  }
  const separator = value.search(/[?#]/u);
  if (separator >= 0) value = value.slice(0, separator);
  if (!value) return null;
  try {
    value = decodeURIComponent(value);
  } catch {
    return false;
  }
  value = value.replaceAll("\\", "/");
  if (/^[A-Z]:\//iu.test(value)) return false;
  const rooted = value.startsWith("/");
  const target = posix.normalize(rooted
    ? value.replace(/^\/+/, "")
    : posix.join(posix.dirname(normalizeGitPath(sourcePath)), value)).replace(/\/+$/u, "");
  if (!target || target === "." || target === ".." || target.startsWith("../") || target.startsWith("/")) {
    return false;
  }
  return target;
}

function sameStringSet(actual, expected) {
  const values = new Set(actual);
  return values.size === actual.length && values.size === expected.size &&
    [...expected].every((value) => values.has(value));
}

function isPrivateCandidatePath(path) {
  const lower = path.toLowerCase();
  return lower.startsWith("docs/research/") ||
    lower.startsWith("docs/qa/") ||
    privateEngineeringFiles.has(path);
}

function normalizeGitPath(path) {
  return String(path).replaceAll("\\", "/");
}

function collectCandidateSnapshot(commitMetadata, sourceTree) {
  const head = gitMaybe(["rev-parse", "--verify", "HEAD"]).trim();
  const headTree = gitMaybe(["rev-parse", "--verify", "HEAD^{tree}"]).trim();
  const remoteNames = lines(gitMaybe(["remote"]));
  return {
    clean: gitMaybe(["status", "--porcelain=v1", "--untracked-files=all", "-z"]).length === 0,
    shallow: gitMaybe(["rev-parse", "--is-shallow-repository"]).trim(),
    headBranch: gitMaybe(["symbolic-ref", "--quiet", "--short", "HEAD"]).trim(),
    head,
    headTree,
    mainHead: gitMaybe(["rev-parse", "--verify", "refs/heads/main"]).trim(),
    commits: lines(gitMaybe(["rev-list", "--all"])),
    roots: lines(gitMaybe(["rev-list", "--max-parents=0", "--all"])),
    localHeads: lines(gitMaybe(["for-each-ref", "--format=%(refname)", "refs/heads"])),
    tags: lines(gitMaybe(["for-each-ref", "--format=%(refname)", "refs/tags"])),
    remotes: remoteNames.map((name) => ({
      name,
      fetchUrls: lines(gitMaybe(["remote", "get-url", "--all", name])),
      pushUrls: lines(gitMaybe(["remote", "get-url", "--push", "--all", name])),
    })),
    metadata: commitMetadata,
    expectedSourceTree: sourceTree,
    indexMatchesHead: gitSucceeds(["diff", "--no-ext-diff", "--no-textconv", "--cached", "--quiet", "HEAD", "--"]),
    worktreeMatchesIndex: gitSucceeds(["diff", "--no-ext-diff", "--no-textconv", "--quiet", "--"]),
  };
}

function candidateTopologyViolations(snapshot) {
  const violations = [];
  const reject = (kind) => violations.push({ kind, surface: "candidate topology" });

  if (!snapshot.clean) reject("dirty-worktree");
  if (snapshot.shallow !== "false") reject("shallow-or-unproved-repository");
  if (snapshot.headBranch !== "main") reject("head-is-not-main");
  if (!snapshot.head || snapshot.mainHead !== snapshot.head) reject("main-head-mismatch");
  if (snapshot.commits.length !== 1) reject("unexpected-commit-count");
  else if (snapshot.commits[0] !== snapshot.head) reject("reachable-commit-is-not-head");
  if (snapshot.roots.length !== 1) reject("unexpected-root-count");
  else if (snapshot.roots[0] !== snapshot.head) reject("root-is-not-head");
  if (snapshot.localHeads.length !== 1 || snapshot.localHeads[0] !== "refs/heads/main") reject("unexpected-local-heads");
  if (snapshot.tags.length !== 0) reject("unexpected-tags");

  if (snapshot.remotes.length !== 1) {
    reject("unexpected-remote-count");
  } else {
    const [remote] = snapshot.remotes;
    if (remote.name !== "origin") reject("unexpected-remote-name");
    if (remote.fetchUrls.length !== 1 || normalizeRepositoryUrl(remote.fetchUrls[0]) !== expectedRepository) {
      reject("unexpected-fetch-url");
    }
    if (remote.pushUrls.length !== 1 || normalizeRepositoryUrl(remote.pushUrls[0]) !== expectedRepository) {
      reject("unexpected-push-url");
    }
  }

  if (!snapshot.indexMatchesHead) reject("index-tree-does-not-match-head");
  if (!snapshot.worktreeMatchesIndex) reject("worktree-does-not-match-index");
  if (!snapshot.headTree || !objectId.test(snapshot.headTree)) reject("missing-or-invalid-head-tree");

  const sourceTree = snapshot.expectedSourceTree?.trim() ?? "";
  if (!sourceTree) reject("missing-source-tree");
  else if (!objectId.test(sourceTree)) reject("invalid-source-tree");
  else if (sourceTree.toLowerCase() !== snapshot.headTree.toLowerCase()) reject("source-tree-does-not-match-head");

  if (snapshot.metadata.length !== 1) {
    reject("unexpected-commit-metadata-count");
  } else {
    const [commit] = snapshot.metadata;
    if (commit.hash !== snapshot.head) reject("metadata-commit-is-not-head");
    if (commit.authorName !== approvedAuthor || commit.authorEmail !== approvedEmail) reject("unapproved-candidate-author");
    if (commit.committerName !== approvedAuthor || commit.committerEmail !== approvedEmail) reject("unapproved-candidate-committer");
  }

  return violations;
}

function readCommitMetadata(revisions = ["--all"]) {
  return lines(gitMaybe(["log", "--format=%H%x09%an%x09%ae%x09%cn%x09%ce", ...revisions])).map((line) => {
    const [hash = "", authorName = "", authorEmail = "", committerName = "", committerEmail = ""] = line.split("\t");
    return { hash, authorName, authorEmail, committerName, committerEmail };
  });
}

function approvedPublicIdentity(name, email) {
  return approvedAutomationIdentities.has(`${name}\u0000${email}`) ||
    (name === approvedAuthor && email === approvedEmail);
}

function inspectRawCommitObjects(revisions) {
  const commits = lines(git(["rev-list", ...revisions]));
  if (commits.some((commit) => !objectId.test(commit))) {
    add("unproved-commit-object", "Git commit objects");
    return;
  }
  if (commits.length === 0) return;
  const raw = gitWithInput(["cat-file", "--batch"], `${commits.join("\n")}\n`, 128 * 1024 * 1024);
  inspectText(raw, "Git commit objects");
}

function readPrePushUpdates() {
  try {
    return parsePrePushUpdatesJson(readFileSync(0, "utf8"));
  } catch {
    throw new Error("Pre-push update data was missing or malformed; refusing the public audit.");
  }
}

function parsePrePushUpdatesJson(input) {
  const parsed = JSON.parse(input);
  if (!Array.isArray(parsed) || parsed.length === 0 || parsed.length > 256) {
    throw new Error("Pre-push update data must contain between 1 and 256 ref updates.");
  }
  return parsed.map((update) => {
    if (!update || typeof update !== "object" || Array.isArray(update)) {
      throw new Error("Pre-push update data contains an invalid entry.");
    }
    const localRef = String(update.localRef ?? "");
    const localOid = String(update.localOid ?? "");
    const remoteRef = String(update.remoteRef ?? "");
    const remoteOid = String(update.remoteOid ?? "");
    if (!validHookRef(localRef, true) || !validHookRef(remoteRef, false) ||
        !validHookOid(localOid) || !validHookOid(remoteOid)) {
      throw new Error("Pre-push update data contains an invalid ref or object id.");
    }
    return { localRef, localOid: localOid.toLowerCase(), remoteRef, remoteOid: remoteOid.toLowerCase() };
  });
}

function validHookRef(value, allowDelete) {
  if (allowDelete && value === "(delete)") return true;
  if (!value.startsWith("refs/") || value.length > 1024 || /[\u0000-\u0020\u007f]/u.test(value)) return false;
  return !["..", "@{", "\\", "~", "^", ":", "?", "*", "["].some((forbidden) => value.includes(forbidden)) &&
    !value.endsWith(".") && !value.endsWith("/") && !value.includes("//");
}

function validHookOid(value) {
  return /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/iu.test(value);
}

function collectPushedRevisions(updates) {
  const revisions = new Set();
  for (const update of updates) {
    if (/^0+$/u.test(update.localOid)) continue;
    let oid = update.localOid.toLowerCase();
    const peeled = new Set();
    let provedCommit = false;
    for (let depth = 0; depth < 64; depth += 1) {
      if (!objectId.test(oid) || peeled.has(oid)) break;
      peeled.add(oid);
      const objectType = gitMaybe(["cat-file", "-t", oid]).trim();
      if (objectType !== "commit" && objectType !== "tag") break;
      const raw = gitMaybe(["cat-file", "-p", oid], 16 * 1024 * 1024);
      inspectText(raw, "pre-push object");
      revisions.add(oid);
      if (objectType === "commit") {
        provedCommit = true;
        break;
      }
      const target = /^object ([0-9a-f]{40}|[0-9a-f]{64})$/imu.exec(raw)?.[1]?.toLowerCase();
      if (!target) break;
      oid = target;
    }
    if (!provedCommit) {
      add("pushed-object-cannot-be-proved", "pre-push object");
    }
  }
  return [...revisions];
}

function inspectHistoricalTrees(revisions) {
  const blobPaths = new Map();
  const raw = git([
    "log",
    "--format=%x00commit%x00%H%x00",
    "--raw",
    "-z",
    "--root",
    "-m",
    "--no-renames",
    "--no-abbrev",
    ...revisions,
  ], 512 * 1024 * 1024);
  const tokens = raw.split("\0");
  for (let index = 0; index < tokens.length; index += 1) {
    const token = tokens[index].trimStart();
    if (!token) continue;
    if (token === "commit") {
      const commit = tokens[index + 1] ?? "";
      if (!objectId.test(commit)) add("unproved-history-tree", "Git history tree");
      index += 1;
      continue;
    }
    if (!token.startsWith(":")) {
      add("unproved-history-tree", "Git history tree");
      continue;
    }
    const header = /^:([0-7]{6}) ([0-7]{6}) ([0-9a-f]+) ([0-9a-f]+) ([A-Z][0-9]*)$/iu.exec(token);
    const path = tokens[index + 1];
    if (!header || typeof path !== "string" || path.length === 0) {
      add("unproved-history-tree", "Git history tree");
      continue;
    }
    index += 1;
    const [, oldMode, newMode, oldOid, newOid] = header;
    const normalizedPath = path.replaceAll("\\", "/");
    inspectPublicationPath(normalizedPath, "historical pathname", true);
    if ([oldMode, newMode].some((mode) => mode === "120000")) {
      add("symlink-artifact", "historical tree mode");
    }
    if ([oldMode, newMode].some((mode) => mode === "160000")) {
      add("gitlink-artifact", "historical tree mode");
    }
    for (const [mode, oid] of [[oldMode, oldOid], [newMode, newOid]]) {
      if ((mode === "100644" || mode === "100755" || mode === "120000") && !/^0+$/u.test(oid)) {
        if (!blobPaths.has(oid)) blobPaths.set(oid, new Set());
        blobPaths.get(oid).add(normalizedPath);
      } else if (!["000000", "040000", "100644", "100755", "120000", "160000"].includes(mode)) {
        add("unproved-history-tree-mode", "Git history tree");
      }
    }
  }
  return blobPaths;
}

async function inspectHistoricalBlobs(revisions, blobPaths) {
  try {
    const objectIds = new Set(revisions.filter((revision) => objectId.test(revision)));
    if (revisions.includes("--all")) {
      for (const oid of lines(gitMaybe(["for-each-ref", "--format=%(objectname)", "refs/tags"]))) {
        if (objectId.test(oid)) objectIds.add(oid.toLowerCase());
      }
    }
    for (const line of lines(git(["rev-list", "--objects", ...revisions], 128 * 1024 * 1024))) {
      const oid = line.split(" ", 1)[0];
      if (objectId.test(oid)) objectIds.add(oid.toLowerCase());
    }
    const request = [...objectIds];
    if (request.length === 0) {
      add("unproved-history-blobs", "Git history blobs");
      return;
    }
    const checked = gitWithInput(
      ["cat-file", "--batch-check=%(objectname) %(objecttype) %(objectsize)"],
      `${request.join("\n")}\n`,
      128 * 1024 * 1024,
    );
    const objects = [];
    for (const line of lines(checked)) {
      const [oid = "", type = "", sizeText = ""] = line.split(" ");
      if (!objectId.test(oid) || !/^\d+$/u.test(sizeText)) {
        add("unproved-history-blobs", "Git history blobs");
        continue;
      }
      if (type !== "blob" && type !== "tag") continue;
      const size = Number(sizeText);
      if (!Number.isSafeInteger(size) || size < 0 || size > 10 * 1024 * 1024) {
        add(type === "blob" ? "oversized-history-blob" : "oversized-history-tag", `Git history ${type}`);
        continue;
      }
      objects.push({ oid: oid.toLowerCase(), type, size });
    }
    await streamGitObjects(objects, (entry, bytes) => {
      const decoded = decodeUtf8Text(bytes);
      if (entry.type === "tag") {
        const tagText = decoded === null ? extractBinaryText(bytes) : decoded;
        inspectText(tagText, "historical tag object");
        inspectTagIdentity(tagText);
        return;
      }
      const paths = blobPaths.get(entry.oid) ?? new Set();
      const binaryPaths = [...paths].filter((path) =>
        reviewedBinaryDigests.has(path) || historicalBinaryAsset.test(path));
      const invalidBinaryPath = binaryPaths.some((path) => !isReviewedBinary(path, bytes));
      if (invalidBinaryPath) {
        add("unapproved-binary-asset", "historical binary content");
      }
      if (binaryPaths.length > 0) {
        inspectText(extractBinaryText(bytes), "historical binary blob", true);
      } else if (decoded === null) {
        inspectText(extractBinaryText(bytes), "historical binary blob", true);
        add("unapproved-binary-asset", "historical binary blob");
      } else {
        inspectText(decoded, "historical text blob");
      }
    });
  } catch {
    add("unproved-history-blobs", "Git history blobs");
  }
}

function inspectTagIdentity(text) {
  const matches = [...String(text).matchAll(/^tagger ([^<>\r\n]+) <([^<>\r\n]+)> ([0-9]+) ([+-][0-9]{4})$/gmu)];
  if (matches.length !== 1) {
    add("unproved-tag-identity", "Git annotated-tag metadata");
    return;
  }
  const [, name, email] = matches[0];
  if (contentHistoryMode) {
    if (!publicContributorIdentity(name, email)) add("non-public-tag-email", "Git annotated-tag metadata");
  } else if (!approvedPublicIdentity(name, email)) {
    add("unapproved-public-tag-tagger", "Git annotated-tag metadata");
  }
}

function streamGitObjects(entries, inspectObject) {
  if (entries.length === 0) return Promise.resolve();
  return new Promise((resolvePromise, rejectPromise) => {
    const child = spawn(gitExecutable, hardenGitArgs(["cat-file", "--batch"]), {
      cwd: root,
      env: hardenedGitEnvironment(),
      stdio: ["pipe", "pipe", "ignore"],
      windowsHide: true,
    });
    let buffer = Buffer.alloc(0);
    let current = null;
    let index = 0;
    let failed = false;
    const fail = () => {
      if (failed) return;
      failed = true;
      child.kill();
      rejectPromise(new Error("Git blob stream could not be proved."));
    };
    child.on("error", fail);
    child.stdout.on("data", (chunk) => {
      if (failed) return;
      buffer = buffer.length === 0 ? chunk : Buffer.concat([buffer, chunk]);
      while (true) {
        if (current === null) {
          const newline = buffer.indexOf(0x0a);
          if (newline < 0) return;
          const header = buffer.subarray(0, newline).toString("ascii");
          buffer = buffer.subarray(newline + 1);
          const match = /^([0-9a-f]+) (blob|tag) (\d+)$/iu.exec(header);
          const expected = entries[index];
          if (!match || !expected || match[1].toLowerCase() !== expected.oid ||
              match[2] !== expected.type || Number(match[3]) !== expected.size) {
            fail();
            return;
          }
          current = expected;
        }
        if (buffer.length < current.size + 1) return;
        if (buffer[current.size] !== 0x0a) {
          fail();
          return;
        }
        inspectObject(current, buffer.subarray(0, current.size));
        buffer = buffer.subarray(current.size + 1);
        current = null;
        index += 1;
      }
    });
    child.on("close", (code) => {
      if (failed) return;
      if (code !== 0 || current !== null || buffer.length !== 0 || index !== entries.length) {
        fail();
        return;
      }
      resolvePromise();
    });
    child.stdin.on("error", fail);
    child.stdin.end(`${entries.map((entry) => entry.oid).join("\n")}\n`);
  });
}

function inspectPublicationPath(file, surface, historical) {
  inspectText(file, surface);
  if (generatedPath.test(file) || releaseBinary.test(file)) add("generated-or-release-artifact", surface);
  if (isPrivateCandidatePath(file)) {
    add("private-engineering-artifact", surface);
  }
  if (file.startsWith("/") || /^[A-Z]:[\\/]/iu.test(file) ||
      file.split("/").some((segment) => segment === ".." || segment === ".")) {
    add("path-outside-repository", surface);
  }
  if (historical && historicalBinaryAsset.test(file) && !publicBinaryAssets.has(file)) {
    add("unapproved-binary-asset", surface);
  }
}

function runSelfTests() {
  for (const rejected of [
    ["--public-histroy"],
    ["--public-history", "unexpected"],
    ["--public-history", "--content-history"],
    ["--candidate-selection", "--public-history"],
    ["--candidate-selection", "--source-tree=abc"],
    ["--candidate", "--source-tree"],
    ["--candidate", "--source-tree=abc", "--source-tree=def"],
  ]) {
    let rejectedArguments = false;
    try {
      parseArguments(rejected);
    } catch {
      rejectedArguments = true;
    }
    if (!rejectedArguments) throw new Error("Publication audit argument parser accepted an unsafe invocation.");
  }
  const sanitized = sanitizedProcessEnvironment({
    PATH: "kept",
    GIT_DIR: "foreign",
    Git_Config_Count: "1",
    GIT_OBJECT_DIRECTORY: "foreign",
    GIT_ALTERNATE_OBJECT_DIRECTORIES: "foreign",
    NODE_OPTIONS: "--require=foreign",
    Node_Path: "foreign",
  });
  if (sanitized.PATH !== "kept" || Object.keys(sanitized).some((key) =>
    key.toUpperCase().startsWith("GIT_") || new Set(["NODE_OPTIONS", "NODE_PATH"]).has(key.toUpperCase()))) {
    throw new Error("Publication audit child environment retained a Git or Node injection variable.");
  }
  const compressedCredential = deflateSync(Buffer.from(["ghp", "_", "Z".repeat(36)].join("")));
  const metadataBearingImage = Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    Buffer.from("Comment\0", "latin1"),
    compressedCredential,
  ]);
  if (isReviewedBinary("docs/assets/screenshot-navigator.png", metadataBearingImage)) {
    throw new Error("Publication audit accepted changed compressed binary metadata by pathname alone.");
  }
  if (isReviewedBinary(
    "docs/assets/screenshot-navigator.png",
    Buffer.from("Internal customer roadmap and confidential launch notes.", "utf8"),
  )) {
    throw new Error("Publication audit accepted UTF-8 text disguised as a reviewed binary.");
  }
  if (!approvedPublicIdentity(approvedAuthor, approvedEmail) ||
      !approvedPublicIdentity("dependabot[bot]", "49699333+dependabot[bot]@users.noreply.github.com") ||
      approvedPublicIdentity("PrivateHandle[bot]", "12345+PrivateHandle@users.noreply.github.com")) {
    throw new Error("Publication audit identity self-test accepted an unapproved public identity.");
  }
  const privateEmailShapes = [
    ["private", "corp"].join("@"),
    ["private", "localhost"].join("@"),
    ["name", "[192.168.1.20]"].join("@"),
    ["\"private\"", "corp.invalid"].join("@"),
  ];
  if (!publicContributorEmail("12345+Contributor@users.noreply.github.com") ||
      privateEmailShapes.some(publicContributorEmail)) {
    throw new Error("Publication audit contributor-email self-test accepted private commit metadata.");
  }
  const reviewedEmailFixtures = [
    "user@host",
    "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
    "node_modules/@types/node",
    "n@exit",
    "n@start",
    "y@v1",
  ];
  if (privateEmailShapes.some((value) => !textFindingKinds(value).includes("private-email-address")) ||
      reviewedEmailFixtures.some((value) => textFindingKinds(value).includes("private-email-address"))) {
    throw new Error("Publication audit content-email self-test missed a private shape or rejected an exact synthetic fixture.");
  }
  if (!publicContributorIdentity("GitHub", "noreply@github.com") ||
      publicContributorIdentity("Private Person", "noreply@github.com")) {
    throw new Error("Publication audit contributor identity self-test mishandled GitHub automation metadata.");
  }
  const tagIdentityFindingStart = findings.length;
  inspectTagIdentity(["object ", "0".repeat(40), "\ntype commit\ntag v1\ntagger Private Tagger <private", "@corp> 1 +0000\n\nSafe note\n"].join(""));
  const tagIdentityFindings = findings.splice(tagIdentityFindingStart);
  if (!tagIdentityFindings.some((finding) => finding.kind === "unapproved-public-tag-tagger")) {
    throw new Error("Publication audit tag-identity self-test accepted private tagger metadata.");
  }
  const findingStart = findings.length;
  inspectPublicationPath("Docs/QA/private-owner-review.md", "case-policy-self-test", false);
  inspectPublicationPath("DOCS/RESEARCH/removed-private-review.md", "case-history-self-test", true);
  const caseFindings = findings.splice(findingStart);
  if (caseFindings.filter((finding) => finding.kind === "private-engineering-artifact").length !== 2) {
    throw new Error("Publication audit path policy did not reject mixed-case private paths.");
  }
  if (candidatePathDigest(["b", "a"]) !== candidatePathDigest(["a", "b"]) ||
      !candidateFileSetViolations(["Case.txt", "case.txt"]).includes("ambiguous-candidate-path") ||
      !candidateFileSetViolations(["README.md"]).includes("required-build-or-test-input-missing") ||
      approvedCandidateUntracked.size !== 0 ||
      !ignoredPublicSourcePath.test("fixtures/private.db") ||
      ignoredGeneratedCandidatePath.test("fixtures/private.db") ||
      !ignoredGeneratedCandidatePath.test("apps/desktop/src-tauri/gen/schema.json")) {
    throw new Error("Publication audit candidate-file-set self-test missed an omitted or ambiguous input.");
  }
  const markdownIndex = candidatePathIndex([
    "README.md",
    "docs/guide.md",
    "docs/assets/icon.png",
  ]);
  const validMarkdown = [
    "[root](../README.md)",
    "[guide](guide.md#section)",
    "![icon](assets/icon.png)",
    "[docs](./)",
    "[anchor](#section)",
    "[external](https://example.com/guide)",
    "```md",
    "[example only](missing-example.md)",
    "```",
  ].join("\n");
  const invalidMarkdown = [
    "[private](qa/private.md)",
    "[missing][missing]",
    "[missing]: absent.md",
    "[outside](../../private.md)",
  ].join("\n");
  if (markdownLocalReferenceViolations("docs/guide.md", validMarkdown, markdownIndex).length !== 0 ||
      markdownLocalReferenceViolations("docs/guide.md", invalidMarkdown, markdownIndex).length !== 3) {
    throw new Error("Publication audit Markdown-reference self-test missed an unavailable local target or rejected a valid link.");
  }
  const unfrozenSelectionViolations = candidateSelectionViolations({
    cached: [],
    clean: false,
    excluded: [],
    head: "",
    headTree: "",
    ignored: [],
    indexMatchesHead: false,
    selected: [],
    untracked: ["uncommitted-production-file.rs"],
    worktreeMatchesIndex: false,
  });
  for (const expected of [
    "source-worktree-is-not-clean",
    "missing-or-invalid-source-head",
    "missing-or-invalid-source-head-tree",
    "source-index-does-not-match-head",
    "source-worktree-does-not-match-index",
    "unexpected-untracked-candidate-input",
  ]) {
    if (!unfrozenSelectionViolations.includes(expected)) {
      throw new Error(`Publication audit source-authority self-test missed ${expected}.`);
    }
  }
  const selectionFixture = {
    cached: [], clean: false, excluded: [], head: "", headTree: "",
    ignored: ["scripts/summarize-jev-reference.py"], indexMatchesHead: false,
    selected: [], untracked: [], worktreeMatchesIndex: false,
  };
  if (candidateSelectionViolations(selectionFixture).includes("ignored-file-under-public-source-tree")) {
    throw new Error("An explicitly private ignored research file blocked source selection.");
  }
  selectionFixture.ignored = ["scripts/hidden-production/"];
  if (!candidateSelectionViolations(selectionFixture).includes("ignored-file-under-public-source-tree")) {
    throw new Error("An ignored public source directory bypassed source selection.");
  }
  const unreviewedPaths = [
    ["D:", "Clients", "PrivateClient", "secret-project"].join("\\"),
    ["", "", "private-server", "Confidential", "project"].join("\\"),
    ["", "", "private-server", "Confidential", "project"].join("/"),
    ["", "Clients", "PrivateClient", "secret-project"].join("\\"),
    ["", "var", "lib", "PrivateClient", "secret-project"].join("/"),
    ["file:///D", "%3A", "/Clients/PrivateClient/secret-project"].join(""),
    ["C:", "AI Secret", "ClientName", "project"].join("\\"),
    ["", "", "server", "share Private", "ClientName", "project"].join("\\"),
    ["C:", "&#92;Users&#92;NamedPerson&#92;private.txt"].join(""),
    ["Use C:", "Work for fixtures then continue safely."].join("\\"),
  ];
  if (unreviewedPaths.some((value) => !textFindingKinds(value).includes("unreviewed-absolute-path"))) {
    throw new Error("Publication audit accepted an unreviewed absolute path literal.");
  }
  if (normalizeRepositoryUrl("git@github.com:jcomlabs/code-hangar.git") !== expectedRepository ||
      normalizeRepositoryUrl("ssh://git@github.com/jcomlabs/code-hangar.git") !== expectedRepository ||
      normalizeRepositoryUrl("http://github.com/jcomlabs/code-hangar.git") === expectedRepository ||
      normalizeRepositoryUrl(["https://person", ":", "credential", "@github.com/jcomlabs/code-hangar.git"].join("")) === expectedRepository) {
    throw new Error("Publication audit self-test rejected an approved transport or accepted an unsafe origin.");
  }
  const positives = [
    String.fromCharCode(88, 80, 82, 73, 90, 69),
    String.fromCharCode(79, 112, 101, 110, 65, 73, 32, 66, 117, 105, 108, 100, 32, 87, 101, 101, 107),
    String.fromCharCode(115, 117, 98, 109, 105, 115, 115, 105, 111, 110, 47, 111, 112, 101, 110, 97, 105, 45, 98, 117, 105, 108, 100, 45, 119, 101, 101, 107),
    String.fromCharCode(68, 101, 118, 112, 111, 115, 116),
  ];
  const negatives = ["retirement result", "release week number 12", "award allocation"];
  if (positives.some((value) => !textFindingKinds(value).includes("retired-campaign-trace"))) {
    throw new Error("Publication audit self-test did not detect a retired campaign marker.");
  }
  if (negatives.some((value) => textFindingKinds(value).includes("retired-campaign-trace"))) {
    throw new Error("Publication audit self-test rejected an unrelated phrase.");
  }
  const campaignPath = ["docs", `${positives[2]}.md`].join("/");
  if (!textFindingKinds(campaignPath).includes("retired-campaign-trace")) {
    throw new Error("Publication audit self-test did not inspect a retired marker in a pathname.");
  }
  const privateIdentifiers = [
    String.fromCharCode(109, 97, 114, 99, 97, 108, 111, 122, 101, 110),
    String.fromCharCode(106, 99, 111, 109, 97),
    String.fromCharCode(111, 112, 101, 110, 115, 97, 119),
  ];
  if (privateIdentifiers.some((value) => !textFindingKinds(value).includes("private-identifier"))) {
    throw new Error("Publication audit self-test did not detect a private identifier.");
  }
  const personalEmail = String.fromCharCode(
    111, 119, 110, 101, 114, 64, 103, 109, 97, 105, 108, 46, 99, 111, 109,
  );
  if (!textFindingKinds(personalEmail).includes("private-email-address")) {
    throw new Error("Publication audit self-test did not detect a private email address.");
  }
  for (const encoded of [personalEmail.replace("@", "&#64;"), personalEmail.replace("@", "\\u0040")]) {
    if (!textFindingKinds(encoded).includes("private-email-address")) {
      throw new Error("Publication audit self-test accepted an encoded private email.");
    }
  }
  const privateScp = ["git@github.com:", "JigSawPT", "/", "CodeHangar.git"].join("");
  for (const form of [privateScp, privateScp.replace(":", "&#58;"), privateScp.replace(":", "\\u003a")]) {
    if (!textFindingKinds(form).includes("stale-private-repository-url")) {
      throw new Error("Publication audit self-test accepted a private SCP repository reference.");
    }
  }
  const imageHost = ["images", ".example.org"].join("");
  const attackerHost = ["attacker", ".example"].join("");
  const remoteUrl = (host, path) => ["ht", "tps", "://", host, path].join("");
  const protocolRelativeUrl = (host, path) => ["/", "/", host, path].join("");
  const remoteImage = ["![status](", remoteUrl(imageHost, "/pixel.svg"), ")"].join("");
  if (!textFindingKinds(remoteImage).includes("remote-image-reference")) {
    throw new Error("Publication audit self-test did not detect a remote image reference.");
  }
  const otherRemoteResources = [
    ["<source srcset=\"", remoteUrl(imageHost, "/pixel.webp"), "\">"].join(""),
    ["body{background:url(", remoteUrl(imageHost, "/pixel.png"), ")}"].join(""),
    ["![track]\n[track]: ", remoteUrl(imageHost, "/pixel.png")].join(""),
    ["<img src=\"", "&#x2f;", "&#x2f;", imageHost, "/pixel.png\">"].join(""),
    ["<svg><feImage href=\"", protocolRelativeUrl(imageHost, "/pixel.svg"), "\" /></svg>"].join(""),
    ["body{background:url(h\\74tps", "://", imageHost, "/pixel.png)}"].join(""),
    ["![x](", "&#x2f;", "&#x2f;", attackerHost, "/pixel.png)"].join(""),
    ["![x](ht", "tps&#x3a;", protocolRelativeUrl(attackerHost, "/pixel.png"), ")"].join(""),
    ["![x][r]\n[r]: ", "&#x2f;", "&#x2f;", attackerHost, "/pixel.png"].join(""),
    ["![r]\n[r]: ", "&#47;", "&#47;", attackerHost, "/pixel.png"].join(""),
    ["![x](ht", "tps\\", "://", attackerHost, "/pixel.png)"].join(""),
    ["![outer ![nested](", remoteUrl(attackerHost, "/pixel.png"), ")](local.png)"].join(""),
    ["![escaped\\]alt](", remoteUrl(attackerHost, "/pixel.png"), ")"].join(""),
    ["body{background-image:image-set(\"", remoteUrl(attackerHost, "/one.png"), "\" 1x)}"].join(""),
    ["body{background:u\\72l(", remoteUrl(attackerHost, "/pixel.png"), ")}"].join(""),
    ["<svg:image href=\"", remoteUrl(attackerHost, "/pixel.svg"), "\" />"].join(""),
    ["<input type=\"image\" src=\"", remoteUrl(attackerHost, "/pixel.png"), "\">"].join(""),
    ["<track src=\"", remoteUrl(attackerHost, "/caption.vtt"), "\">"].join(""),
    ["<base href=\"", remoteUrl(attackerHost, "/assets/"), "\"><img src=\"pixel.png\">"].join(""),
    ["<img src=\"ht", "tps:\\\\", attackerHost, "\\pixel.png\">"].join(""),
  ];
  if (otherRemoteResources.some((value) => !textFindingKinds(value).includes("remote-image-reference"))) {
    throw new Error("Publication audit self-test did not detect an HTML or CSS remote resource.");
  }
  const invalidHostResources = [
    ["![fixture](", remoteUrl("assets.example.invalid", "/fixture.png"), ")"].join(""),
    ["<img src=\"", protocolRelativeUrl("assets.example.invalid", "/fixture.png"), "\">"].join(""),
  ];
  if (invalidHostResources.some((value) => textFindingKinds(value).includes("remote-image-reference"))) {
    throw new Error("Publication audit rejected a reserved .invalid fixture resource.");
  }
  const privateUser = ["Private", "Person"].join("");
  const userPaths = [
    ["D:", "Users", privateUser, "private"].join("\\"),
    ["\\\\server", "Users", privateUser, "private"].join("\\"),
    ["", "mnt", "d", "Users", privateUser, "private"].join("/"),
    ["", "home", privateUser, "private"].join("/"),
  ];
  if (userPaths.some((value) => !textFindingKinds(value).includes("non-synthetic-user-path"))) {
    throw new Error("Publication audit self-test did not detect a non-synthetic local user path.");
  }
  const syntheticUserPaths = [
    ["C:", "Users", "sample-person", "fixture"].join("\\"),
    ["", "home", "sample-person", "fixture"].join("/"),
  ];
  if (syntheticUserPaths.some((value) => textFindingKinds(value).includes("non-synthetic-user-path"))) {
    throw new Error("Publication audit rejected the exact reviewed sample-person fixture identity.");
  }
  const binaryEmail = Buffer.concat([
    Buffer.from([0xff, 0xd8, 0xff, 0x00]),
    Buffer.from(String.fromCharCode(111, 119, 110, 101, 114, 64, 103, 109, 97, 105, 108, 46, 99, 111, 109)),
  ]);
  if (!textFindingKinds(extractBinaryText(binaryEmail), true).includes("private-email-address") ||
      textFindingKinds("random@bytes", true).includes("private-email-address")) {
    throw new Error("Publication audit self-test did not inspect printable binary metadata.");
  }
  if (decodeUtf8Text(binaryEmail) !== null) {
    throw new Error("Publication audit self-test treated binary bytes as safe UTF-8 text.");
  }

  const hookOid = "d".repeat(40);
  const parsedUpdates = parsePrePushUpdatesJson(JSON.stringify([{
    localRef: "refs/heads/raw-object",
    localOid: hookOid,
    remoteRef: "refs/heads/main",
    remoteOid: "0".repeat(40),
  }]));
  if (parsedUpdates.length !== 1 || parsedUpdates[0].localOid !== hookOid) {
    throw new Error("Publication audit self-test did not bind a pushed object id.");
  }

  const head = "a".repeat(40);
  const tree = "b".repeat(40);
  const baseline = {
    clean: true,
    shallow: "false",
    headBranch: "main",
    head,
    headTree: tree,
    mainHead: head,
    commits: [head],
    roots: [head],
    localHeads: ["refs/heads/main"],
    tags: [],
    remotes: [
      {
        name: "origin",
        fetchUrls: [`${expectedRepository}.git`],
        pushUrls: [`${expectedRepository}.git`],
      },
    ],
    metadata: [
      {
        hash: head,
        authorName: approvedAuthor,
        authorEmail: approvedEmail,
        committerName: approvedAuthor,
        committerEmail: approvedEmail,
      },
    ],
    expectedSourceTree: tree,
    indexMatchesHead: true,
    worktreeMatchesIndex: true,
  };
  if (candidateTopologyViolations(baseline).length !== 0) {
    throw new Error("Publication candidate topology self-test rejected the valid baseline.");
  }

  const cases = [
    ["dirty-worktree", (value) => (value.clean = false)],
    ["shallow-or-unproved-repository", (value) => (value.shallow = "true")],
    ["head-is-not-main", (value) => (value.headBranch = "release")],
    ["main-head-mismatch", (value) => (value.mainHead = "c".repeat(40))],
    ["unexpected-commit-count", (value) => value.commits.push("c".repeat(40))],
    ["reachable-commit-is-not-head", (value) => (value.commits = ["c".repeat(40)])],
    ["unexpected-root-count", (value) => value.roots.push("c".repeat(40))],
    ["root-is-not-head", (value) => (value.roots = ["c".repeat(40)])],
    ["unexpected-local-heads", (value) => value.localHeads.push("refs/heads/release")],
    ["unexpected-tags", (value) => value.tags.push("refs/tags/v0.1.3")],
    ["unexpected-remote-count", (value) => value.remotes.push(clone(value.remotes[0]))],
    ["unexpected-remote-name", (value) => (value.remotes[0].name = "public")],
    ["unexpected-fetch-url", (value) => (value.remotes[0].fetchUrls = ["https://example.invalid/code-hangar.git"])],
    ["unexpected-push-url", (value) => (value.remotes[0].pushUrls = ["https://example.invalid/code-hangar.git"])],
    ["index-tree-does-not-match-head", (value) => (value.indexMatchesHead = false)],
    ["worktree-does-not-match-index", (value) => (value.worktreeMatchesIndex = false)],
    ["missing-or-invalid-head-tree", (value) => (value.headTree = "")],
    ["missing-source-tree", (value) => (value.expectedSourceTree = null)],
    ["invalid-source-tree", (value) => (value.expectedSourceTree = "not-an-object-id")],
    ["source-tree-does-not-match-head", (value) => (value.expectedSourceTree = "c".repeat(40))],
    ["unexpected-commit-metadata-count", (value) => value.metadata.push(clone(value.metadata[0]))],
    ["metadata-commit-is-not-head", (value) => (value.metadata[0].hash = "c".repeat(40))],
    ["unapproved-candidate-author", (value) => (value.metadata[0].authorName = "Someone Else")],
    ["unapproved-candidate-committer", (value) => (value.metadata[0].committerEmail = "someone@example.invalid")],
  ];
  for (const [expectedKind, mutate] of cases) {
    const fixture = clone(baseline);
    mutate(fixture);
    const kinds = candidateTopologyViolations(fixture).map((violation) => violation.kind);
    if (!kinds.includes(expectedKind)) {
      throw new Error(`Publication candidate topology self-test missed ${expectedKind}.`);
    }
  }

  const evidence = createCandidateEvidence(baseline, {
    completedAtUtc: "2026-08-28T00:00:00.0000000Z",
    trackedFileCount: 100,
    textFileCount: 80,
  });
  if (evidence.documentType !== publicationEvidenceSchema || evidence.status !== "PASS" ||
      evidence.source.gitCommit !== head || evidence.source.gitTree !== tree ||
      evidence.source.sourceTreeDirty !== false || evidence.invocation.candidate !== true ||
      evidence.invocation.sourceTree !== tree ||
      JSON.stringify(evidence.testIds) !== JSON.stringify([publicationCandidateTestId])) {
    throw new Error("Publication candidate evidence self-test did not bind the exact clean candidate identity and claim.");
  }
  const invalidEvidenceSnapshot = clone(baseline);
  invalidEvidenceSnapshot.tags.push("refs/tags/v0.1.3");
  let invalidEvidenceRejected = false;
  try {
    createCandidateEvidence(invalidEvidenceSnapshot, {
      completedAtUtc: "2026-08-28T00:00:00.0000000Z",
      trackedFileCount: 100,
      textFileCount: 80,
    });
  } catch {
    invalidEvidenceRejected = true;
  }
  if (!invalidEvidenceRejected) {
    throw new Error("Publication candidate evidence self-test accepted an invalid candidate topology.");
  }
  let worktreeEvidenceRejected = false;
  try {
    assertCandidateEvidenceRequest(false, true, ".local/acceptance/v0.1.3/publication-audit/selftest");
  } catch {
    worktreeEvidenceRejected = true;
  }
  if (!worktreeEvidenceRejected) {
    throw new Error("Publication candidate evidence self-test allowed worktree mode to request candidate proof.");
  }
  assertCandidateEvidenceRequest(true, true, ".local/acceptance/v0.1.3/publication-audit/selftest");
}

function textFindingKinds(text, binary = false) {
  const kinds = new Set();
  for (const view of publicationTextViews(text)) {
    if (staleRepository.test(view)) kinds.add("stale-private-repository-url");
    if (hasRemoteImageReference(view)) kinds.add("remote-image-reference");
    if (hasUnreviewedAbsolutePath(view)) kinds.add("unreviewed-absolute-path");
    if (hasRetiredCampaignTrace(view)) kinds.add("retired-campaign-trace");
    if (hasPrivateIdentifier(view)) kinds.add("private-identifier");
    for (const match of view.matchAll(emailAddress)) {
      const address = match[0].toLowerCase();
      const domain = address.slice(address.lastIndexOf("@") + 1);
      if (binary && !domain.includes(".") && !domain.startsWith("[")) continue;
      if (!publicEmailDomains.has(domain) && !reviewedSyntheticEmailAddresses.has(address)) {
        kinds.add("private-email-address");
      }
    }
    emailAddress.lastIndex = 0;
    for (const match of view.matchAll(windowsUserPath)) {
      if (!placeholderUsers.has(match[1].toLowerCase())) kinds.add("non-synthetic-user-path");
    }
    windowsUserPath.lastIndex = 0;
    for (const pattern of [uncUserPath, wslUserPath, posixUserPath]) {
      for (const match of view.matchAll(pattern)) {
        if (!placeholderUsers.has(match[1].toLowerCase())) kinds.add("non-synthetic-user-path");
      }
      pattern.lastIndex = 0;
    }
  }
  return [...kinds];
}

function inspectText(text, surface, binary = false) {
  for (const kind of textFindingKinds(text, binary)) add(kind, surface);
}

function parseArguments(argumentsList) {
  const booleans = new Set([
    "--candidate",
    "--candidate-selection",
    "--content-history",
    "--pre-push-updates",
    "--public-history",
    "--self-test",
  ]);
  const values = new Set(["--evidence-dir", "--source-tree"]);
  const parsed = new Map();
  for (let index = 0; index < argumentsList.length; index += 1) {
    const raw = argumentsList[index];
    const equals = raw.indexOf("=");
    const name = equals < 0 ? raw : raw.slice(0, equals);
    if (booleans.has(name)) {
      if (equals >= 0 || parsed.has(name)) throw new Error(`Invalid or duplicate publication-audit option: ${name}`);
      parsed.set(name, true);
      continue;
    }
    if (!values.has(name) || parsed.has(name)) {
      throw new Error("Unknown, positional or duplicate publication-audit argument.");
    }
    const value = equals >= 0 ? raw.slice(equals + 1) : argumentsList[++index];
    if (!value || value.startsWith("--")) throw new Error(`Missing value for publication-audit option: ${name}`);
    parsed.set(name, value);
  }
  const modes = ["--candidate", "--candidate-selection", "--content-history", "--public-history", "--self-test"]
    .filter((name) => parsed.has(name));
  if (modes.length > 1) throw new Error("Publication-audit modes are mutually exclusive.");
  if (parsed.has("--source-tree") && !parsed.has("--candidate")) {
    throw new Error("--source-tree is accepted only with --candidate.");
  }
  return parsed;
}

function normalizeRepositoryUrl(value) {
  return canonicalPublicRepositoryUrl(value) ?? "[unapproved repository]";
}

function publicContributorEmail(email) {
  const value = String(email);
  const suffix = "@users.noreply.github.com";
  if (!value.toLowerCase().endsWith(suffix)) return false;
  const local = value.slice(0, -suffix.length);
  return /^[A-Z0-9](?:[A-Z0-9._+-]{0,126}[A-Z0-9])?$/iu.test(local) && !local.includes("..");
}

function publicContributorIdentity(name, email) {
  return publicContributorEmail(email) || approvedAutomationIdentities.has(`${name}\u0000${email}`);
}

function lines(value) {
  return value.split(/\r?\n/u).filter(Boolean);
}

function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

function hasRetiredCampaignTrace(text) {
  const tokens = [...text.replaceAll("\\", "/").matchAll(markerToken)].map((match) => match[0].toLowerCase());
  markerToken.lastIndex = 0;
  for (let start = 0; start < tokens.length; start += 1) {
    let candidate = "";
    for (let width = 0; width < 4 && start + width < tokens.length; width += 1) {
      candidate = width === 0 ? tokens[start] : `${candidate} ${tokens[start + width]}`;
      if (!retiredCampaignLengths.has(candidate.length)) continue;
      const digest = createHash("sha256").update(candidate).digest("hex");
      if (retiredCampaignDigests.has(digest)) return true;
    }
  }
  return false;
}

function hasPrivateIdentifier(text) {
  const tokens = text.match(markerToken) ?? [];
  markerToken.lastIndex = 0;
  return tokens.some((token) => privateIdentifierDigests.has(
    createHash("sha256").update(token.toLowerCase()).digest("hex"),
  ));
}

function isReviewedBinary(path, bytes) {
  const expected = reviewedBinaryDigests.get(path);
  return typeof expected === "string" && createHash("sha256").update(bytes).digest("hex") === expected;
}

function hasUnreviewedAbsolutePath(text) {
  for (const pattern of [
      windowsAbsolutePath,
      uncAbsolutePath,
      forwardUncAbsolutePath,
      windowsRootRelativePath,
      environmentAbsolutePath,
      posixAbsolutePath,
    ]) {
      for (const match of text.matchAll(pattern)) {
        const candidate = match[1] || match[0];
        const normalized = normalizeAbsolutePath(candidate);
        const digest = createHash("sha256").update(normalized).digest("hex");
        if (!reviewedAbsolutePathDigests.has(digest)) {
          pattern.lastIndex = 0;
          return true;
        }
      }
      pattern.lastIndex = 0;
  }
  return false;
}

function normalizeAbsolutePath(raw) {
  let value = decodePercentRuns(decodeHtmlEntities(String(raw)))
    .trim()
    .replace(/[.,;]+$/gu, "");
  const wasUnc = /^\\{2,}/u.test(value) || value.startsWith("//");
  value = value.replace(/\\+/gu, "/").replace(/\/{2,}/gu, "/");
  if (wasUnc) value = `//${value.replace(/^\/+/, "")}`;
  const prefix = value.startsWith("//") ? "//" : (/^[a-z]:\//iu.exec(value)?.[0] ?? "");
  const remainder = prefix ? value.slice(prefix.length) : value;
  const segments = [];
  for (const segment of remainder.split("/")) {
    if (!segment || segment === ".") continue;
    if (segment === "..") {
      segments.pop();
      continue;
    }
    segments.push(segment);
  }
  return `${prefix}${segments.join("/")}`.toLowerCase().replace(/\/$/u, "");
}

function hasRemoteImageReference(text) {
  const normalizedMarkdown = normalizeMarkdownResourceValue(text);
  if (/!\[/u.test(normalizedMarkdown)) {
    for (const definition of normalizedMarkdown.matchAll(markdownReferenceDefinition)) {
      if (isExternalResourceValue(definition[2] || definition[3] || "")) {
        markdownReferenceDefinition.lastIndex = 0;
        return true;
      }
    }
    markdownReferenceDefinition.lastIndex = 0;
  }

  const imageReferences = new Set();
  for (const match of text.matchAll(markdownImageReferenceUse)) {
    const label = (match[2] || match[1]).trim().replace(/\s+/gu, " ").toLowerCase();
    if (label) imageReferences.add(label);
  }
  markdownImageReferenceUse.lastIndex = 0;
  for (const match of text.matchAll(markdownImageShortcutUse)) {
    const label = match[1].trim().replace(/\s+/gu, " ").toLowerCase();
    if (label) imageReferences.add(label);
  }
  markdownImageShortcutUse.lastIndex = 0;
  for (const match of text.matchAll(markdownReferenceDefinition)) {
    const label = match[1].trim().replace(/\s+/gu, " ").toLowerCase();
    const destination = match[2] || match[3] || "";
    if (imageReferences.has(label) && isExternalResourceValue(normalizeMarkdownResourceValue(destination))) {
      markdownReferenceDefinition.lastIndex = 0;
      return true;
    }
  }
  markdownReferenceDefinition.lastIndex = 0;

  for (const match of text.matchAll(markdownImageInlineDestination)) {
    const destination = match[1] || match[2] || "";
    if (isExternalResourceValue(normalizeMarkdownResourceValue(destination))) {
      markdownImageInlineDestination.lastIndex = 0;
      return true;
    }
  }
  markdownImageInlineDestination.lastIndex = 0;

  const normalizedHtml = decodeHtmlEntities(text);
  for (const pattern of [htmlResourceAttribute, htmlMetaRefresh]) {
    for (const match of normalizedHtml.matchAll(pattern)) {
      const value = match.slice(1).find(Boolean) ?? "";
      if (isExternalResourceValue(decodeHtmlEntities(value))) {
        pattern.lastIndex = 0;
        return true;
      }
    }
    pattern.lastIndex = 0;
  }
  const normalizedCss = decodeCssEscapes(decodeHtmlEntities(text));
  for (const match of normalizedCss.matchAll(remoteCssResource)) {
    const value = match.slice(1).find(Boolean) ?? "";
    if (isExternalResourceValue(decodeCssEscapes(decodeHtmlEntities(value)))) {
      remoteCssResource.lastIndex = 0;
      return true;
    }
  }
  remoteCssResource.lastIndex = 0;
  for (const match of normalizedCss.matchAll(/(?<![A-Z0-9_.])(?:url|(?:-webkit-)?image-set)\(([^)]{0,8192})\)|@import\s+([^;\r\n]{0,8192})/giu)) {
    if (isExternalResourceValue(match[1] || match[2] || "")) return true;
  }
  return false;
}

function isExternalResourceValue(raw) {
  const value = decodeHtmlEntities(String(raw)).trim().replace(/[\t\r\n]/gu, "");
  const candidates = [value, ...(value.match(/(?:https?:)?\/\/[^\s"'()<>,;]+/giu) ?? [])];
  for (const candidate of candidates) {
    try {
      const parsed = new URL(candidate.startsWith("//") ? `https:${candidate}` : candidate,
        "file:///codehangar-publication/");
      if ((parsed.protocol === "http:" || parsed.protocol === "https:") &&
          !parsed.hostname.toLowerCase().endsWith(".invalid")) return true;
    } catch {
      if (/^(?:https?:|\/\/)/iu.test(candidate)) return true;
    }
  }
  return false;
}

function normalizeMarkdownResourceValue(value) {
  return decodeHtmlEntities(String(value)).replace(
    /\\([!"#$%&'()*+,\-./:;<=>?@[\\\]^_`{|}~])/gu,
    "$1",
  );
}

function decodeCssEscapes(value) {
  return value.replace(/\\(?:([0-9a-f]{1,6})[ \t\r\n\f]?|(.))/giu, (_escape, hex, literal) => {
    if (!hex) return literal ?? "";
    const point = Number.parseInt(hex, 16);
    if (point <= 0 || point > 0x10ffff || (point >= 0xd800 && point <= 0xdfff)) return "\uFFFD";
    return String.fromCodePoint(point);
  });
}

function decodeUtf8Text(bytes) {
  if (bytes.includes(0)) return null;
  try {
    const text = utf8Decoder.decode(bytes);
    return /[\u0001-\u0008\u000b\u000c\u000e-\u001f]/u.test(text) ? null : text;
  } catch {
    return null;
  }
}

function extractBinaryText(bytes) {
  // EXIF, XMP and archive metadata commonly hold ASCII or UTF-16 strings. The
  // audit never renders those values, but still subjects them to the same
  // privacy rules as source text.
  const latin = bytes.toString("latin1").match(/[\x20-\x7e]{4,}/gu) ?? [];
  const utf16Le = [];
  const utf16Be = [];
  for (let offset = 0; offset + 1 < bytes.length; offset += 1) {
    const first = bytes[offset];
    const second = bytes[offset + 1];
    if (second === 0 && first >= 0x20 && first <= 0x7e) {
      let value = "";
      let cursor = offset;
      while (cursor + 1 < bytes.length && bytes[cursor + 1] === 0 && bytes[cursor] >= 0x20 && bytes[cursor] <= 0x7e) {
        value += String.fromCharCode(bytes[cursor]);
        cursor += 2;
      }
      if (value.length >= 4) utf16Le.push(value);
      offset = Math.max(offset, cursor - 1);
    } else if (first === 0 && second >= 0x20 && second <= 0x7e) {
      let value = "";
      let cursor = offset;
      while (cursor + 1 < bytes.length && bytes[cursor] === 0 && bytes[cursor + 1] >= 0x20 && bytes[cursor + 1] <= 0x7e) {
        value += String.fromCharCode(bytes[cursor + 1]);
        cursor += 2;
      }
      if (value.length >= 4) utf16Be.push(value);
      offset = Math.max(offset, cursor - 1);
    }
  }
  return [...latin, ...utf16Le, ...utf16Be].join("\n");
}

function add(kind, surface) {
  findings.push({ kind, surface });
}

function git(args, maxBuffer = 32 * 1024 * 1024) {
  return execFileSync(gitExecutable, hardenGitArgs(args), {
    cwd: root,
    encoding: "utf8",
    windowsHide: true,
    maxBuffer,
    env: hardenedGitEnvironment(),
  });
}

function gitWithInput(args, input, maxBuffer = 32 * 1024 * 1024) {
  return execFileSync(gitExecutable, hardenGitArgs(args), {
    cwd: root,
    encoding: "utf8",
    windowsHide: true,
    input,
    maxBuffer,
    env: hardenedGitEnvironment(),
  });
}

function gitMaybe(args, maxBuffer = 32 * 1024 * 1024) {
  try {
    return execFileSync(gitExecutable, hardenGitArgs(args), {
      cwd: root,
      encoding: "utf8",
      windowsHide: true,
      maxBuffer,
      stdio: ["ignore", "pipe", "ignore"],
      env: hardenedGitEnvironment(),
    });
  } catch {
    return "";
  }
}

function gitSucceeds(args) {
  try {
    execFileSync(gitExecutable, hardenGitArgs(args), {
      cwd: root,
      windowsHide: true,
      stdio: "ignore",
      env: hardenedGitEnvironment(),
    });
    return true;
  } catch {
    return false;
  }
}

function hardenGitArgs(args) {
  return [
    "--no-pager",
    "--no-replace-objects",
    `--git-dir=${resolve(root, ".git")}`,
    `--work-tree=${root}`,
    "-c", "core.fsmonitor=false",
    "-c", "core.untrackedCache=false",
    "-c", "submodule.recurse=false",
    ...args,
  ];
}

function hardenedGitEnvironment() {
  return {
    ...sanitizedProcessEnvironment(),
    GIT_NO_LAZY_FETCH: "1",
    GIT_NO_REPLACE_OBJECTS: "1",
    GIT_OPTIONAL_LOCKS: "0",
    GIT_PAGER: "cat",
    GIT_TERMINAL_PROMPT: "0",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: process.platform === "win32" ? "NUL" : "/dev/null",
  };
}

function sanitizedProcessEnvironment(source = process.env) {
  const environment = {};
  for (const [key, value] of Object.entries(source)) {
    const upper = key.toUpperCase();
    if (upper.startsWith("GIT_") || upper === "NODE_OPTIONS" || upper === "NODE_PATH" ||
        upper === "CODEHANGAR_GIT_EXECUTABLE") continue;
    environment[key] = value;
  }
  return environment;
}

// One folder can answer to two spellings. Beside every long folder name Windows keeps
// an old short one, with a tilde and a digit in it, and both open the same folder. Git
// expands those short names and Node's realpath keeps them, so comparing the two
// spellings as text can call one folder two folders, which would let a tool planted
// inside the repository look like an outside one. Ask the filesystem instead: walk the
// candidate's own parents and compare each one's volume and entry with the root's. An
// identity we cannot read counts as inside, so this never accepts more than the text
// comparison accepted.
function filesystemIdentity(targetPath) {
  try {
    const target = statSync(targetPath, { bigint: true });
    if (target.ino === 0n) return null;
    return `${String(target.dev)}:${String(target.ino)}`;
  } catch {
    return null;
  }
}

function isInsideDirectory(candidatePath, rootPath) {
  const rootIdentity = filesystemIdentity(rootPath);
  if (rootIdentity === null) return true;
  let current = resolve(candidatePath);
  for (;;) {
    if (filesystemIdentity(current) === rootIdentity) return true;
    const parent = dirname(current);
    if (parent === current) return false;
    current = parent;
  }
}

function resolveTool(name, rejectedRoot) {
  const canonicalRejectedRoot = realpathSync(resolve(rejectedRoot));
  const pathKey = process.platform === "win32" ? Object.keys(process.env).find((key) => key.toLowerCase() === "path") : "PATH";
  const value = pathKey ? (process.env[pathKey] ?? "") : "";
  const names = process.platform === "win32" && !extname(name) ? [`${name}.exe`] : [name];
  for (const rawDirectory of value.split(delimiter)) {
    const directory = rawDirectory.trim().replace(/^"|"$/gu, "");
    if (!directory || !isAbsolute(directory)) continue;
    for (const candidateName of names) {
      try {
        const candidatePath = resolve(directory, candidateName);
        const canonicalCandidate = realpathSync(candidatePath);
        const candidate = statSync(canonicalCandidate);
        if (isInsideDirectory(canonicalCandidate, canonicalRejectedRoot)) continue;
        if (candidate.isFile()) return canonicalCandidate;
      } catch {
        // Keep searching absolute PATH entries outside the repository.
      }
    }
  }
  throw new Error(`Trusted ${name} executable was not found outside the repository`);
}

function validateExternalTool(executable, rejectedRoot, label) {
  const canonicalRejectedRoot = realpathSync(resolve(rejectedRoot));
  const canonicalCandidate = realpathSync(resolve(executable));
  const candidate = statSync(canonicalCandidate);
  if (!candidate.isFile() || isInsideDirectory(canonicalCandidate, canonicalRejectedRoot)) {
    throw new Error(`${label} executable was not proved outside the repository`);
  }
  return canonicalCandidate;
}
