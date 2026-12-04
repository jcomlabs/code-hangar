// Credential shapes and private keys, nothing else. Paths, e-mail addresses, user names and other
// identity privacy are the publication audit's job (`npm run audit:publication`), so running this
// script alone is not a privacy check: a tree with no secrets in it can still carry private paths.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, lstatSync, readFileSync, realpathSync, statSync } from "node:fs";
import { delimiter, dirname, extname, isAbsolute, resolve, sep } from "node:path";
import { TextDecoder } from "node:util";
import { publicationTextViews } from "./publication-text-views.mjs";

let fatalReported = false;
function reportFatalScanFailure() {
  if (fatalReported) return;
  fatalReported = true;
  console.error("Secret scan could not prove a safe result; diagnostic details are intentionally suppressed.");
  process.exitCode = 2;
}
process.on("uncaughtException", reportFatalScanFailure);
process.on("unhandledRejection", reportFatalScanFailure);

const MAX_TEXT_FILE_BYTES = 10 * 1024 * 1024;
const objectId = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/iu;
const detectors = [
  ["aws-access-key", /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/u],
  ["aws-secret-access-key", /\bAWS_SECRET_ACCESS_KEY\s*[:=]\s*["']?[A-Za-z0-9/+=]{40}(?:["']|\s|$)/iu],
  ["aws-session-token", /\bAWS_SESSION_TOKEN\s*[:=]\s*["']?[A-Za-z0-9/+=]{80,}(?:["']|\s|$)/iu],
  ["github-token", /\b(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{50,})\b/u],
  ["openai-style-key", /\bsk-(?:proj-|live-)?[A-Za-z0-9_-]{24,}\b/u],
  ["google-api-key", /\bAIza[0-9A-Za-z_-]{35}\b/u],
  ["slack-token", /\bxox[baprs]-[A-Za-z0-9-]{20,}\b/u],
  ["stripe-live-key", /\b(?:sk|rk)_live_[0-9A-Za-z]{20,}\b/u],
  ["hugging-face-token", /\bhf_[A-Za-z0-9]{30,}\b/u],
  ["npm-token", /\bnpm_[A-Za-z0-9]{30,}\b/u],
  ["npm-auth-token", /(?:^|\s|\/)\/?[^\r\n]*:_authToken\s*=\s*["']?[A-Za-z0-9._~+/=-]{20,}["']?/imu],
  ["gitlab-token", /\bglpat-[A-Za-z0-9_-]{18,}\b/u],
  ["groq-token", /\bgsk_[A-Za-z0-9]{32,}\b/u],
  ["xai-token", /\bxai-[A-Za-z0-9]{32,}\b/u],
  ["digitalocean-token", /\bdop_v1_[A-Za-z0-9]{40,}\b/u],
  ["azure-openai-key", /\bAZURE_OPENAI_KEY\s*=\s*["']?[A-Za-z0-9+/=_-]{24,}/u],
  ["credentialed-uri", /\b(?:https?|postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis):\/\/[^\s/:@"']+:[A-Za-z0-9._~!$&()*+,;=%-]{6,}@[^\s"'<>]+/iu],
  ["azure-storage-account-key", /\bAccountKey=[A-Za-z0-9+/]{40,}={0,2}(?:;|\s|$)/u],
  ["jwt-token", /\beyJ[A-Za-z0-9_-]{7,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b/u],
];

// These exact inert values exercise the product's own secret blocking. Keeping
// the allowlist exact prevents a real value with a similar prefix from passing.
const syntheticFixtures = [
  "AKIAIOSFODNN7EXAMPLE",
  "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
  "sk-ABCDEF1234567890ABCDEFGH",
  "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123",
  "sk-abcdefghijklmnopqrstuvwxyz123456",
  "sk-FIXTUREexample0123456789",
  "sk-test-12345678901234567890",
  // The send-gate coverage test: these prove the product refuses a GitHub app
  // token, an OAuth token and an OpenRouter key. Exact, inert, and shaped so a
  // real value with the same prefix still trips every detector above.
  "ghs_FIXTUREabcdefghijklmnopqrstuvwxyz01",
  "gho_FIXTUREabcdefghijklmnopqrstuvwxyz01",
  "sk-or-v1-FIXTURE0123456789abcdef0123456789abcdef0123456789abcdef",
  // The Codex sign-in redaction test's project-key sample (an in-order alphabet, not
  // a key). The worktree now builds it at run time, but earlier local snapshot
  // commits still carry it as one literal, and history is scanned with --all.
  "sk-proj-ABCDEFGHIJKLMNOPQRSTUV",
  // The masking tests of Docs search, What changed and conversation search: made-up
  // project-key samples (a descending keyboard run and a word), never real keys.
  "sk-proj-Zq3XyW9vU8tS7rQ6pO5nM4lK3jI2hG1f",
  "sk-proj-zebrafishAbCdEfGhIjKlMnOpQrStUv",
  "hf_QwErTyUiOpAsDfGhJkLzXcVbNmQwErTy",
  "npm_QwErTyUiOpAsDfGhJkLzXcVbNmQwErTy12",
  "glpat-QwErTyUiOpAsDfGh12",
  "gsk_QwErTyUiOpAsDfGhJkLzXcVbNmQwErTyUiOpAsDf",
  "xai-QwErTyUiOpAsDfGhJkLzXcVbNmQwErTyUiOpAsDf",
  "dop_v1_qwertyuiopasdfghjklzxcvbnm0123456789qwertyuiopasdfghjklzxcvb",
  "AZURE_OPENAI_KEY=0123456789abcdef0123456789abcdef",
  "postgres://app:hunter2pass@db.example.invalid:5432/app",
  "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
  "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NSJ9.QwErTyUiOpAsDfGhJkLzXcVbNm",
];
// Earlier local commits used a literal PEM header in two detector unit tests.
// Scrub only the complete, inert Rust call expressions. A PEM marker anywhere
// else, including in the same files with real material or different context,
// must continue to fail closed.
const syntheticPrivateKeyTestExpressions = (() => {
  const marker = ["-----BEGIN RSA ", "PRIVATE KEY-----"].join("");
  return [
    [`secret_reasons(\"`, marker, `\\n...\")`].join(""),
    [`redact_secrets(\"`, marker, `\")`].join(""),
  ];
})();

const root = resolve(process.cwd());
const git = process.env.CODEHANGAR_GIT_EXECUTABLE
  ? validateExternalTool(process.env.CODEHANGAR_GIT_EXECUTABLE, root, "Git")
  : resolveTool("git", root);
const utf8Decoder = new TextDecoder("utf-8", { fatal: true });
const argv = process.argv.slice(2);
const prePushUpdatesMode = argv.includes("--pre-push-updates");
if (argv.some((argument) => argument !== "--pre-push-updates")) {
  throw new Error("Unknown secret-scan argument.");
}
const findings = [];
if (runGitMaybe(["rev-parse", "--is-shallow-repository"], 1024 * 1024).trim() !== "false") {
  findings.push({ surface: "git-metadata", detector: "shallow-or-unproved-repository" });
}
if (runGitMaybe(["config", "--local", "--get-regexp", "^extensions\\.partialclone$"], 1024 * 1024).trim() ||
    runGitMaybe(["config", "--local", "--get-regexp", "^remote\\..*\\.promisor$"], 1024 * 1024).trim()) {
  findings.push({ surface: "git-metadata", detector: "partial-or-promisor-repository" });
}
const pushedUpdates = prePushUpdatesMode ? readPrePushUpdates() : [];
const pushedRevisions = collectPushedRevisions(pushedUpdates);
const historyRevisions = ["--all", ...pushedRevisions];
const files = runGit(["ls-files", "--cached", "--others", "--exclude-standard", "-z"], 16 * 1024 * 1024)
  .split("\0")
  .filter(Boolean);

let scanned = 0;
let skippedBinaryOrLarge = 0;
for (const file of files) {
  inspect(file.replaceAll("\\", "/"), { surface: "worktree-path" });
  const absolute = resolve(root, file);
  if (absolute !== root && !absolute.startsWith(`${root}${sep}`)) {
    throw new Error(`Refusing to scan path outside repository: ${file}`);
  }
  if (!existsSync(absolute)) continue;
  const info = lstatSync(absolute);
  if (info.isSymbolicLink()) {
    findings.push({ surface: "worktree", detector: "symbolic-link" });
    continue;
  }
  if (info.isDirectory()) continue;
  if (info.size > MAX_TEXT_FILE_BYTES) {
    skippedBinaryOrLarge += 1;
    findings.push({ surface: "worktree", detector: "oversized-unscanned-file" });
    continue;
  }
  const bytes = readFileSync(absolute);
  const decoded = decodeUtf8Text(bytes);
  if (decoded === null) {
    skippedBinaryOrLarge += 1;
    inspect(extractBinaryText(bytes), { surface: "worktree-binary" });
    continue;
  }
  scanned += 1;
  inspect(decoded, { surface: "worktree", file: file.replaceAll("\\", "/") });
}

const history = runGit([
  "log",
  "--format=",
  "--no-ext-diff",
  "--no-textconv",
  "--no-color",
  "--text",
  "-p",
  ...historyRevisions,
  "--",
  ".",
], 512 * 1024 * 1024);
inspect(history, { surface: "history" });
await inspectReachableBlobs(historyRevisions);
const historyMessages = runGit(["log", "--format=%B", ...historyRevisions], 64 * 1024 * 1024);
inspect(historyMessages, { surface: "history-messages" });
for (const update of pushedUpdates) {
  inspect(`${update.localRef}\n${update.remoteRef}`, { surface: "pre-push-refs" });
}
const refsAndAnnotations = runGit([
  "for-each-ref",
  "--format=%(refname)%00%(contents)",
  "refs/heads",
  "refs/remotes",
  "refs/tags",
], 64 * 1024 * 1024);
inspect(refsAndAnnotations, { surface: "refs-and-annotations" });
const replacementRefs = runGit(["for-each-ref", "--format=%(refname)", "refs/replace"], 4 * 1024 * 1024);
if (replacementRefs.trim()) findings.push({ surface: "git-metadata", detector: "git-history-replacement" });
const graftsPath = runGit(["rev-parse", "--git-path", "info/grafts"], 1024 * 1024).trim();
if (graftsPath && existsSync(graftsPath)) findings.push({ surface: "git-metadata", detector: "git-history-graft" });

if (findings.length > 0) {
  console.error("Potential high-confidence secrets detected; matching values and paths are intentionally not printed:");
  const counts = new Map();
  for (const finding of findings) counts.set(finding.detector, (counts.get(finding.detector) ?? 0) + 1);
  for (const [detector, count] of [...counts].sort(([left], [right]) => left.localeCompare(right))) {
    console.error(`- ${detector}: ${count}`);
  }
  process.exitCode = 1;
} else {
  console.log(`Secret scan passed: ${scanned} text files plus Git patches, messages and refs checked; ${skippedBinaryOrLarge} binary/large file(s) skipped.`);
}

function inspect(text, location) {
  const seen = new Set();
  for (const view of publicationTextViews(scrubPrivateKeyTestExpressions(text))) {
    if (containsPrivateKey(view)) seen.add("private-key");
    for (const [detector, pattern] of detectors) {
      const all = new RegExp(pattern.source, `${pattern.flags}g`);
      for (const match of view.matchAll(all)) {
        if (syntheticFixtures.includes(match[0])) continue;
        // Long text is read in overlapping windows (publication-text-views.mjs), and a
        // window can end inside an allowlisted fixture. The cut piece is long enough to
        // match on its own and is not the exact fixture, so it was reported: the scan
        // failed or passed depending on where the last commit moved the history text
        // (28 Nov 2026). The next window overlaps by 16 KiB and holds the fixture whole,
        // so a match cut by the end of this view that is the start of an exact fixture
        // is that fixture.
        const cutByViewEnd = match.index + match[0].length === view.length;
        if (cutByViewEnd && syntheticFixtures.some((fixture) => fixture.startsWith(match[0]))) continue;
        seen.add(detector);
      }
    }
  }
  for (const detector of seen) findings.push({ ...location, detector });
}

function readPrePushUpdates() {
  let parsed;
  try {
    parsed = JSON.parse(readFileSync(0, "utf8"));
  } catch {
    throw new Error("Pre-push update data was missing or malformed; refusing the secret scan.");
  }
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
        !objectId.test(localOid) || !objectId.test(remoteOid)) {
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
      const objectType = runGit(["cat-file", "-t", oid], 1024 * 1024).trim();
      if (objectType !== "commit" && objectType !== "tag") break;
      const raw = runGit(["cat-file", "-p", oid], 16 * 1024 * 1024);
      inspect(raw, { surface: "pre-push-object" });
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
      findings.push({ surface: "pre-push-object", detector: "unproved-pushed-object" });
    }
  }
  return [...revisions];
}

function containsPrivateKey(text) {
  const puttyMarker = ["PuTTY-User-", "Key-File-"].join("");
  const privateLines = ["Private-", "Lines:"].join("");
  if (new RegExp(`${puttyMarker}(?:2|3):`, "u").test(text) &&
      new RegExp(`(?:^|\\n)${privateLines}\\s*\\d+`, "u").test(text)) {
    return true;
  }
  if (text.includes(["---- BEGIN SSH2 ", "ENCRYPTED PRIVATE KEY ----"].join(""))) return true;
  const labels = [
    "PRIVATE KEY",
    "ENCRYPTED PRIVATE KEY",
    "RSA PRIVATE KEY",
    "EC PRIVATE KEY",
    "DSA PRIVATE KEY",
    "OPENSSH PRIVATE KEY",
    "SSH2 ENCRYPTED PRIVATE KEY",
    "PGP PRIVATE KEY BLOCK",
  ];
  return labels.some((label) => text.includes(["-----BEGIN ", label, "-----"].join("")));
}

function scrubPrivateKeyTestExpressions(text) {
  let output = text;
  for (const expression of syntheticPrivateKeyTestExpressions) {
    output = output.replaceAll(expression, "[synthetic-private-key-test-expression]");
  }
  return output;
}

async function inspectReachableBlobs(revisions) {
  try {
    const objectIds = new Set(revisions.filter((revision) => objectId.test(revision)));
    if (revisions.includes("--all")) {
      for (const oid of runGit(["for-each-ref", "--format=%(objectname)", "refs/tags"], 16 * 1024 * 1024).split(/\r?\n/u)) {
        if (objectId.test(oid)) objectIds.add(oid.toLowerCase());
      }
    }
    for (const line of runGit(["rev-list", "--objects", ...revisions], 128 * 1024 * 1024).split(/\r?\n/u)) {
      const oid = line.split(" ", 1)[0];
      if (objectId.test(oid)) objectIds.add(oid.toLowerCase());
    }
    const request = [...objectIds];
    if (request.length === 0) {
      findings.push({ surface: "history-blobs", detector: "unproved-history-blobs" });
      return;
    }
    const checked = runGitWithInput(
      ["cat-file", "--batch-check=%(objectname) %(objecttype) %(objectsize)"],
      `${request.join("\n")}\n`,
      128 * 1024 * 1024,
    );
    const objects = [];
    for (const line of checked.split(/\r?\n/u).filter(Boolean)) {
      const [oid = "", type = "", sizeText = ""] = line.split(" ");
      if (!objectId.test(oid) || !/^\d+$/u.test(sizeText)) {
        findings.push({ surface: "history-blobs", detector: "unproved-history-blobs" });
        continue;
      }
      if (!new Set(["blob", "commit", "tag"]).has(type)) continue;
      const size = Number(sizeText);
      if (!Number.isSafeInteger(size) || size < 0 || size > MAX_TEXT_FILE_BYTES) {
        findings.push({ surface: "history-objects", detector: "oversized-unscanned-history-object" });
        continue;
      }
      objects.push({ oid: oid.toLowerCase(), type, size });
    }
    await streamGitObjects(objects, (entry, bytes) => {
      const decoded = decodeUtf8Text(bytes);
      const text = decoded === null ? extractBinaryText(bytes) : decoded;
      const format = decoded === null ? "binary" : "text";
      inspect(text, { surface: `history-${format}-${entry.type}` });
    });
  } catch {
    findings.push({ surface: "history-objects", detector: "unproved-history-objects" });
  }
}

function streamGitObjects(entries, inspectObject) {
  if (entries.length === 0) return Promise.resolve();
  return new Promise((resolvePromise, rejectPromise) => {
    const child = spawn(git, hardenGitArgs(["cat-file", "--batch"]), {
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
          const match = /^([0-9a-f]+) (blob|commit|tag) (\d+)$/iu.exec(header);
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

function runGit(args, maxBuffer) {
  return execFileSync(git, hardenGitArgs(args), {
    cwd: root,
    encoding: "utf8",
    windowsHide: true,
    maxBuffer,
    env: hardenedGitEnvironment(),
  });
}

function runGitWithInput(args, input, maxBuffer) {
  return execFileSync(git, hardenGitArgs(args), {
    cwd: root,
    encoding: "utf8",
    windowsHide: true,
    input,
    maxBuffer,
    env: hardenedGitEnvironment(),
  });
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

function runGitMaybe(args, maxBuffer) {
  try {
    return runGit(args, maxBuffer);
  } catch {
    return "";
  }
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
  const latin = bytes.toString("latin1").match(/[\x20-\x7e]{4,}/gu) ?? [];
  const utf16 = [];
  for (const littleEndian of [true, false]) {
    for (let offset = 0; offset + 1 < bytes.length; offset += 1) {
      let value = "";
      let cursor = offset;
      while (cursor + 1 < bytes.length) {
        const character = littleEndian ? bytes[cursor] : bytes[cursor + 1];
        const zero = littleEndian ? bytes[cursor + 1] : bytes[cursor];
        if (zero !== 0 || character < 0x20 || character > 0x7e) break;
        value += String.fromCharCode(character);
        cursor += 2;
      }
      if (value.length >= 4) {
        utf16.push(value);
        offset = Math.max(offset, cursor - 1);
      }
    }
  }
  return [...latin, ...utf16].join("\n");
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
        const candidatePath = realpathSync(resolve(directory, candidateName));
        const candidate = statSync(candidatePath);
        if (isInsideDirectory(candidatePath, canonicalRejectedRoot)) continue;
        if (candidate.isFile()) return candidatePath;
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
