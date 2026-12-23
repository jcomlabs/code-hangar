import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync, realpathSync, statSync } from "node:fs";
import { delimiter, dirname, extname, isAbsolute, join, resolve } from "node:path";
import { classifyPublicationRemote } from "./publication-remote-policy.mjs";

let fatalReported = false;
function reportFatalGuardFailure() {
  if (fatalReported) return;
  fatalReported = true;
  console.error("Code Hangar: push refused because the local guard could not prove a safe result; local details are intentionally suppressed.");
  process.exitCode = 2;
}
process.on("uncaughtException", reportFatalGuardFailure);
process.on("unhandledRejection", reportFatalGuardFailure);

if (process.argv.includes("--self-test")) {
  const publicForms = [
    "https://github.com/jcomlabs/code-hangar",
    "https://github.com/jcomlabs/code-hangar.git",
    "HTTPS://GITHUB.COM/JCOMLABS/CODE-HANGAR.GIT/",
    "ssh://git@github.com/jcomlabs/code-hangar.git",
    "ssh://git@ssh.github.com:443/jcomlabs/code-hangar.git",
    "git@github.com:jcomlabs/code-hangar.git",
  ];
  const localForms = [
    "C:/local/code-hangar.git",
    "../local/code-hangar.git",
    "./local/code-hangar.git",
    "/var/tmp/code-hangar.git",
    "file:///C:/local/code-hangar.git",
  ];
  const refusedNetworkForms = [
    "https://github.com/example/another-repository.git",
    "https://github.example/jcomlabs/code-hangar.git",
    "git@github.com:jcomlabs/code-hangar-not-public.git",
    "git@github.com:/jcomlabs/code-hangar.git",
    "git@github-alias:jcomlabs/code-hangar.git",
    "git@attacker.invalid:jcomlabs/code-hangar.git",
    "ext::ssh git@github.com %S jcomlabs/code-hangar.git",
    "github::jcomlabs/code-hangar.git",
    "ssh://git@github.com/%2Fjcomlabs/code-hangar.git",
    "git://github.com/jcomlabs/code-hangar.git",
    "http://github.com/jcomlabs/code-hangar.git",
    "git@github.com.:jcomlabs/code-hangar.git",
    "git@ssh.github.com:jcomlabs/code-hangar.git",
    "https://github.com/jcomlabs/code%2Dhangar.git",
    ["https://account", ":", "credential", "@github.com/jcomlabs/code-hangar.git"].join(""),
  ];
  for (const value of publicForms) assert(classifyPublicationRemote(value) === "public", "a supported public GitHub remote form was missed");
  for (const value of localForms) assert(classifyPublicationRemote(value) === "local", "a local Git remote was not recognized as local");
  for (const value of refusedNetworkForms) {
    assert(classifyPublicationRemote(value) === "network", "an unsupported network Git remote did not fail closed");
  }
  assert(
    classifyRemoteSet(publicForms[0], [publicForms[1], refusedNetworkForms[1]]) === "refuse",
    "a public push URL mixed with an unproved push URL was accepted",
  );
  assert(
    classifyRemoteSet(publicForms[0], [publicForms[1]]) === "public",
    "equivalent canonical public push URLs were refused",
  );
  assert(
    classifyRemoteSet(localForms[0], [localForms[1]]) === "local",
    "equivalent local push URLs were refused",
  );
  assert(classifyRemoteSet("", [publicForms[0]]) === "refuse", "a missing authoritative hook URL was accepted");
  const oid = "a".repeat(40);
  const updates = parseHookUpdates(`refs/heads/private-sha ${oid} refs/heads/main ${"0".repeat(40)}\n`);
  assert(updates.length === 1 && updates[0].localOid === oid, "a raw object-id push was not captured");
  assertThrows(() => parseHookUpdates(""), "empty public push input was accepted");
  assertThrows(() => parseHookUpdates(`refs/heads/main ${oid} invalid ${"0".repeat(40)}\n`), "an invalid remote ref was accepted");
  assertThrows(() => parseHookUpdates(`refs/heads/main ${oid} refs/heads/other ${"0".repeat(40)}\n`), "a custom public branch was accepted");
  assertThrows(() => parseHookUpdates(`refs/heads/main ${oid} refs/tags/v1 ${"0".repeat(40)}\n`), "a public tag was accepted without an explicit policy");
  assertThrows(() => parseHookUpdates(`(delete) ${"0".repeat(40)} refs/heads/main ${oid}\n`), "deletion of public main was accepted");
  console.log("Pre-push publication guard self-test passed: public remote forms and exact pushed objects are recognized without exposing their values.");
  process.exit(0);
}

const root = realpathSync(resolve(process.cwd()));
assertOutsideRepository(process.execPath, root, "Node.js");
const remoteName = process.argv[2] ?? "";
const hookRemoteUrl = process.argv[3] ?? "";
const configuredPushUrls = new Set();
const git = process.env.CODEHANGAR_GIT_EXECUTABLE
  ? validateExternalTool(process.env.CODEHANGAR_GIT_EXECUTABLE, root, "Git")
  : resolveTool("git", root);
const gitEnvironment = hardenedGitEnvironment();
if (remoteName && remoteName !== ".") {
  try {
    const resolved = execFileSync(git, hardenGitArgs(["remote", "get-url", "--push", "--all", remoteName]), {
      cwd: root,
      encoding: "utf8",
      windowsHide: true,
      stdio: ["ignore", "pipe", "ignore"],
      maxBuffer: 1024 * 1024,
      env: gitEnvironment,
    });
    for (const value of resolved.split(/\r?\n/u).filter(Boolean)) configuredPushUrls.add(value);
  } catch {
    // The URL supplied by Git below remains authoritative for a literal URL.
  }
}
const remoteDecision = classifyRemoteSet(hookRemoteUrl, [...configuredPushUrls]);
if (remoteDecision !== "public" && remoteDecision !== "local") {
  console.error("Code Hangar: push refused because the destination is not a proved local path or the canonical public repository.");
  process.exit(1);
}

let updates;
try {
  updates = parseHookUpdates(readFileSync(0, "utf8"));
} catch {
  console.error("Code Hangar: push refused because Git's ref update list could not be validated.");
  process.exit(1);
}

const audit = join(root, "scripts", "publication-audit.mjs");
console.error("Code Hangar: checking the exact objects and complete history for private material before any push...");
// Only the maintainer pushes to the public repository, from a PC that has the list of private names.
const auditArguments = ["--public-history", "--pre-push-updates", ...(remoteDecision === "public" ? ["--require-private-terms"] : [])];
const result = spawnSync(process.execPath, [audit, ...auditArguments], {
  cwd: root,
  input: JSON.stringify(updates),
  encoding: "utf8",
  windowsHide: true,
  maxBuffer: 4 * 1024 * 1024,
  stdio: ["pipe", "pipe", "pipe"],
  env: hardenedNodeEnvironment(git),
});
if (result.error || result.status !== 0) {
  console.error("Code Hangar: push refused. Use an isolated sanitized checkout containing only program source and synthetic examples.");
  process.exit(1);
}
const secretScan = join(root, "scripts", "secret-scan.mjs");
const secretResult = spawnSync(process.execPath, [secretScan, "--pre-push-updates"], {
  cwd: root,
  input: JSON.stringify(updates),
  encoding: "utf8",
  windowsHide: true,
  maxBuffer: 4 * 1024 * 1024,
  stdio: ["pipe", "pipe", "pipe"],
  env: hardenedNodeEnvironment(git),
});
if (secretResult.error || secretResult.status !== 0) {
  console.error("Code Hangar: push refused because the exact pushed objects did not pass the secret scan.");
  process.exit(1);
}

function parseHookUpdates(input) {
  const lines = String(input).split(/\r?\n/u).filter((line) => line.length > 0);
  if (lines.length === 0 || lines.length > 256) throw new Error("invalid update count");
  const remoteRefs = new Set();
  return lines.map((line) => {
    const fields = line.split(" ");
    if (fields.length !== 4) throw new Error("invalid update shape");
    const [localRef, localOid, remoteRef, remoteOid] = fields;
    if (!validHookRef(localRef, true) || !validHookRef(remoteRef, false) ||
        !validHookOid(localOid) || !validHookOid(remoteOid)) {
      throw new Error("invalid update value");
    }
    // This repository publishes one branch. New namespaces and deletions must
    // receive a separate, reviewed policy before they can be pushed.
    if (remoteRef !== "refs/heads/main" || localRef === "(delete)" || /^0+$/u.test(localOid) || remoteRefs.has(remoteRef)) {
      throw new Error("unsupported public ref update");
    }
    remoteRefs.add(remoteRef);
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

function classifyRemoteSet(authoritativeUrl, configuredUrls) {
  const authoritative = String(authoritativeUrl).trim();
  if (!authoritative) return "refuse";
  const expected = classifyPublicationRemote(authoritative);
  if (expected === "network") return "refuse";
  for (const value of configuredUrls) {
    const candidate = String(value).trim();
    if (!candidate || classifyPublicationRemote(candidate) !== expected) return "refuse";
  }
  return expected;
}

function resolveTool(name, rejectedRoot) {
  const pathKey = process.platform === "win32" ? Object.keys(process.env).find((key) => key.toLowerCase() === "path") : "PATH";
  const value = pathKey ? (process.env[pathKey] ?? "") : "";
  const names = process.platform === "win32" && !extname(name) ? [`${name}.exe`] : [name];
  for (const rawDirectory of value.split(delimiter)) {
    const directory = rawDirectory.trim().replace(/^"|"$/gu, "");
    if (!directory || !isAbsolute(directory)) continue;
    for (const candidateName of names) {
      try {
        const candidate = realpathSync(resolve(directory, candidateName));
        if (!statSync(candidate).isFile()) continue;
        assertOutsideRepository(candidate, rejectedRoot, name);
        return candidate;
      } catch {
        // Keep searching absolute PATH entries outside the repository.
      }
    }
  }
  throw new Error(`External ${name} executable was not found outside the repository`);
}

function validateExternalTool(executable, rejectedRoot, label) {
  const canonical = realpathSync(resolve(executable));
  if (!statSync(canonical).isFile()) throw new Error(`${label} is not a file`);
  assertOutsideRepository(canonical, rejectedRoot, label);
  return canonical;
}

function sanitizedProcessEnvironment() {
  const environment = {};
  for (const [key, value] of Object.entries(process.env)) {
    const upper = key.toUpperCase();
    if (upper.startsWith("GIT_") || upper === "NODE_OPTIONS" || upper === "NODE_PATH" ||
        upper === "CODEHANGAR_GIT_EXECUTABLE") continue;
    environment[key] = value;
  }
  return environment;
}

function hardenGitArgs(args) {
  return [
    "--no-pager",
    "--no-replace-objects",
    `--git-dir=${join(root, ".git")}`,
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

function hardenedNodeEnvironment(gitExecutable) {
  return {
    ...sanitizedProcessEnvironment(),
    CODEHANGAR_GIT_EXECUTABLE: gitExecutable,
  };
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

function assertOutsideRepository(executable, rejectedRoot, label) {
  const canonical = realpathSync(executable);
  if (isInsideDirectory(canonical, rejectedRoot)) {
    throw new Error(`${label} resolved inside the repository`);
  }
}

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

function assertThrows(callback, message) {
  try {
    callback();
  } catch {
    return;
  }
  throw new Error(message);
}
