import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { delimiter, dirname, extname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { sanitizedChildEnvironment } from "./local-git-boundary.mjs";

const sourceRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const scanner = join(sourceRoot, "scripts", "secret-scan.mjs");
const git = resolveTool("git", sourceRoot);
const candidate = mkdtempSync(join(tmpdir(), "codehangar-secret-scan-"));
const redirectedCandidate = mkdtempSync(join(tmpdir(), "codehangar-secret-scan-redirect-"));
const encodedCandidates = [];

try {
  runGit(["init"], candidate);
  runGit(["config", "user.name", "Security Test"], candidate);
  runGit(["config", "user.email", "security-test@example.invalid"], candidate);
  writeFileSync(join(candidate, "README.md"), "# Scanner fixture\n", "utf8");
  runGit(["add", "README.md"], candidate);
  runGit(["commit", "-m", "Safe fixture"], candidate);

  const safe = runScanner(candidate);
  assert(safe.status === 0, `safe fixture failed:\n${safe.stderr || safe.stdout}`);

  // Long text is scanned in 1 MiB windows. A window that ends inside an allowlisted
  // fixture holds a cut piece long enough to match; it must not be reported, or the
  // scan passes and fails with wherever the last commit moved the text. A key that
  // is not a fixture is still reported when a window cuts it.
  {
    const scannerSource = readFileSync(scanner, "utf8");
    const azureFixture = scannerSource.match(/"(AZURE_OPENAI_KEY=[A-Za-z0-9+/=_-]{24,})"/u)?.[1];
    assert(Boolean(azureFixture), "the scanner no longer lists its Azure fixture");
    const name = azureFixture.slice(0, azureFixture.indexOf("=") + 1);
    const windowSize = 1024 * 1024;
    const cutAfter = 28;
    // A line break before the name: the detector wants a word boundary there.
    const padding = "x".repeat(windowSize - name.length - cutAfter - 1) + String.fromCharCode(10);
    const tail = `\n${"y".repeat(64)}\n`;

    const windowRepository = (label) => {
      const directory = mkdtempSync(join(tmpdir(), `codehangar-secret-window-${label}-`));
      encodedCandidates.push(directory);
      runGit(["init"], directory);
      runGit(["config", "user.name", "Security Test"], directory);
      runGit(["config", "user.email", "security-test@example.invalid"], directory);
      writeFileSync(join(directory, "README.md"), "# Scanner fixture" + String.fromCharCode(10), "utf8");
      runGit(["add", "README.md"], directory);
      runGit(["commit", "-m", "Safe fixture"], directory);
      return directory;
    };

    const cutFixture = windowRepository("fixture");
    writeFileSync(join(cutFixture, "long.txt"), `${padding}${azureFixture}${tail}`, "utf8");
    const cutFixtureResult = runScanner(cutFixture);
    assert(cutFixtureResult.status === 0, `an allowlisted fixture cut by a window was reported:\n${cutFixtureResult.stderr}`);

    const cutKey = windowRepository("key");
    const otherKey = `${name}${"Q7".repeat(20)}`;
    writeFileSync(join(cutKey, "long.txt"), `${padding}${otherKey}${tail}`, "utf8");
    const cutKeyResult = runScanner(cutKey);
    assert(cutKeyResult.status !== 0 && cutKeyResult.stderr.includes("azure-openai-key"), "a key cut by a window passed");
    assert(!cutKeyResult.stderr.includes(otherKey), "window result leaked the key");

    // The case the cut-window rule could hide: a different key that begins with the
    // fixture's own first characters and is cut inside them. The piece in the first
    // window is a fixture prefix and is skipped there; the next window holds the whole
    // key, which is no fixture, so it is still reported.
    const lookalike = windowRepository("lookalike");
    const lookalikeKey = `${azureFixture.slice(0, name.length + cutAfter)}${"Zz9".repeat(8)}`;
    assert(lookalikeKey !== azureFixture && !azureFixture.startsWith(lookalikeKey), "the look-alike key is the fixture itself");
    writeFileSync(join(lookalike, "long.txt"), `${padding}${lookalikeKey}${tail}`, "utf8");
    const lookalikeResult = runScanner(lookalike);
    assert(lookalikeResult.status !== 0 && lookalikeResult.stderr.includes("azure-openai-key"), "a key that begins like a fixture and is cut by a window passed");
    assert(!lookalikeResult.stderr.includes(lookalikeKey), "window result leaked the look-alike key");
  }

  // Each form gets an isolated repository. A prior finding must never make a
  // later worktree, deleted-history or exact-push assertion pass by accident.
  const token = ["ghp", "_", "V".repeat(36)].join("");
  for (const [form, encoded] of [
    ["raw", token],
    ["html", token.replace("_", "&#95;")],
    ["unicode", token.replace("_", "\\u005f")],
  ]) {
    const directory = mkdtempSync(join(tmpdir(), `codehangar-secret-${form}-`));
    encodedCandidates.push(directory);
    runGit(["init"], directory);
    runGit(["config", "user.name", "Security Test"], directory);
    runGit(["config", "user.email", "security-test@example.invalid"], directory);
    writeFileSync(join(directory, "README.md"), "Safe baseline\n", "utf8");
    runGit(["add", "README.md"], directory);
    runGit(["commit", "-m", "Safe baseline"], directory);
    const initialHead = runGit(["rev-parse", "HEAD"], directory).trim();
    writeFileSync(join(directory, "encoded.txt"), `${encoded}\n`, "utf8");
    const worktreeResult = runScanner(directory);
    assert(worktreeResult.status !== 0 && worktreeResult.stderr.includes("github-token"), `${form} worktree credential passed`);
    assert(!worktreeResult.stderr.includes(token) && !worktreeResult.stderr.includes(directory), `${form} worktree result leaked data`);
    runGit(["add", "encoded.txt"], directory);
    runGit(["commit", "-m", "Credential fixture"], directory);
    const credentialCommit = runGit(["rev-parse", "HEAD"], directory).trim();
    runGit(["rm", "encoded.txt"], directory);
    runGit(["commit", "-m", "Remove fixture"], directory);
    const historyResult = runScanner(directory);
    assert(historyResult.status !== 0 && historyResult.stderr.includes("github-token"), `${form} deleted history credential passed`);
    runGit(["reset", "--hard", initialHead], directory);
    const pushResult = runScanner(directory, ["--pre-push-updates"], JSON.stringify([{
      localRef: "refs/heads/fixture",
      localOid: credentialCommit,
      remoteRef: "refs/heads/main",
      remoteOid: "0".repeat(40),
    }]));
    assert(pushResult.status !== 0 && pushResult.stderr.includes("github-token"), `${form} exact pushed object passed`);
    assert(!pushResult.stderr.includes(token) && !pushResult.stderr.includes(directory), `${form} push result leaked data`);
  }

  runGit(["init"], redirectedCandidate);
  runGit(["config", "user.name", "Security Test"], redirectedCandidate);
  runGit(["config", "user.email", "security-test@example.invalid"], redirectedCandidate);
  writeFileSync(join(redirectedCandidate, "README.md"), "# Safe decoy\n", "utf8");
  runGit(["add", "README.md"], redirectedCandidate);
  runGit(["commit", "-m", "Safe decoy"], redirectedCandidate);
  const environmentSecret = ["ghp", "_", "E".repeat(36)].join("");
  writeFileSync(join(candidate, "environment-secret.txt"), `${environmentSecret}\n`, "utf8");
  const environmentBlocked = runScanner(candidate, [], undefined, {
    GIT_DIR: join(redirectedCandidate, ".git"),
    GIT_WORK_TREE: redirectedCandidate,
    GIT_COMMON_DIR: join(redirectedCandidate, ".git"),
    GIT_EXEC_PATH: join(redirectedCandidate, "git-exec"),
    GIT_CONFIG_COUNT: "1",
    GIT_CONFIG_KEY_0: "core.hooksPath",
    GIT_CONFIG_VALUE_0: join(redirectedCandidate, "hooks"),
    GIT_CONFIG_PARAMETERS: "'core.hooksPath=foreign'",
    GIT_CEILING_DIRECTORIES: candidate,
    GIT_NAMESPACE: "foreign",
    GIT_INDEX_FILE: join(redirectedCandidate, ".git", "index"),
    GIT_SHALLOW_FILE: join(redirectedCandidate, ".git", "shallow"),
    GIT_REPLACE_REF_BASE: "refs/foreign/",
    GIT_ATTR_NOSYSTEM: "1",
    GIT_SSH_COMMAND: "foreign-ssh-command",
    GIT_OBJECT_DIRECTORY: join(redirectedCandidate, ".git", "objects"),
    GIT_ALTERNATE_OBJECT_DIRECTORIES: join(redirectedCandidate, ".git", "objects"),
  });
  assert(environmentBlocked.status !== 0, "Git environment selectors redirected the secret scan to a safe decoy");
  assert(environmentBlocked.stderr.includes("github-token"), "the intended worktree was not scanned after Git environment cleanup");
  assert(!environmentBlocked.stderr.includes(environmentSecret), "Git environment failure output leaked the credential value");
  assert(!environmentBlocked.stderr.includes(candidate), "Git environment failure output leaked the candidate path");
  unlinkSync(join(candidate, "environment-secret.txt"));

  const marker = "TOP-SECRET-MARKER";
  const pathSecret = ["ghp", "_", "P".repeat(36)].join("");
  const secrets = [
    ["ASIA", "K".repeat(16)].join(""),
    ["AWS", "_SECRET_ACCESS_KEY=", "L".repeat(40)].join(""),
    ["AWS", "_SESSION_TOKEN=", "M".repeat(96)].join(""),
    ["hf", "_", "A".repeat(32)].join(""),
    ["npm", "_", "B".repeat(36)].join(""),
    ["glpat", "-", "C".repeat(24)].join(""),
    ["gsk", "_", "E".repeat(40)].join(""),
    ["xai", "-", "F".repeat(40)].join(""),
    ["dop", "_v1_", "G".repeat(48)].join(""),
    ["AZURE", "_OPENAI_KEY=", "H".repeat(32)].join(""),
    ["postgres", "://service:", "longpassword", "@database.example.invalid/app"].join(""),
    ["Account", "Key=", "D".repeat(44), ";"].join(""),
    ["//registry.npmjs.org/:_auth", "Token=", "N".repeat(40)].join(""),
    ["eyJ", "hbGciOiJIUzI1NiJ9", ".", "eyJzdWIiOiJmaXh0dXJlIn0", ".", "S".repeat(32)].join(""),
  ];
  const privateKeyFixtures = [
    "ENCRYPTED PRIVATE KEY",
    "DSA PRIVATE KEY",
    "PGP PRIVATE KEY BLOCK",
  ].map((label) => ["-----BEGIN ", label, "-----\nprivate-material\n-----END ", label, "-----"].join(""));
  privateKeyFixtures.push(["-----BEGIN ", "OPENSSH PRIVATE KEY", "-----\ntruncated-private-material"].join(""));
  privateKeyFixtures.push([
    "PuTTY-User-Key-File-", "3: ssh-ed25519\nEncryption: aes256-cbc\nPrivate-Lines: 1\nfixture-material",
  ].join(""));
  privateKeyFixtures.push(["---- BEGIN SSH2 ", "ENCRYPTED PRIVATE KEY ----\nfixture-material"].join(""));
  writeFileSync(
    join(candidate, "private-credentials.txt"),
    `${marker}\n${secrets.join("\n")}\n${privateKeyFixtures.join("\n")}\n`,
    "utf8",
  );
  writeFileSync(join(candidate, `${pathSecret}.txt`), "path detector fixture\n", "utf8");
  const blocked = runScanner(candidate);
  assert(blocked.status !== 0, "representative credentials were not blocked");
  for (const detector of [
    "hugging-face-token",
    "aws-access-key",
    "aws-secret-access-key",
    "aws-session-token",
    "npm-token",
    "npm-auth-token",
    "gitlab-token",
    "groq-token",
    "xai-token",
    "digitalocean-token",
    "azure-openai-key",
    "credentialed-uri",
    "azure-storage-account-key",
    "jwt-token",
    "github-token",
    "private-key",
  ]) {
    assert(blocked.stderr.includes(`${detector}: 1`), `${detector} was not reported exactly once`);
  }
  assert(!blocked.stderr.includes("private-credentials"), "failure output leaked the credential filename");
  assert(!blocked.stderr.includes(marker), "failure output leaked file contents");
  assert(!blocked.stderr.includes(pathSecret), "failure output leaked a credential-bearing pathname");
  for (const secret of secrets) assert(!blocked.stderr.includes(secret), "failure output leaked a credential value");

  unlinkSync(join(candidate, "private-credentials.txt"));
  unlinkSync(join(candidate, `${pathSecret}.txt`));
  const binarySecret = ["hf", "_", "Z".repeat(32)].join("");
  writeFileSync(
    join(candidate, "metadata-fixture.bin"),
    Buffer.concat([Buffer.from([0xff, 0xd8, 0xff, 0x00]), Buffer.from(`metadata=${binarySecret}\0`, "latin1")]),
  );
  const binaryBlocked = runScanner(candidate);
  assert(binaryBlocked.status !== 0, "a credential in printable binary metadata was not blocked");
  assert(binaryBlocked.stderr.includes("hugging-face-token"), "binary metadata did not reach the provider detector");
  assert(!binaryBlocked.stderr.includes(binarySecret), "failure output leaked a credential from binary metadata");
  unlinkSync(join(candidate, "metadata-fixture.bin"));

  const originalHead = runGit(["rev-parse", "HEAD"], candidate).trim();
  const rawPushSecret = ["ghp", "_", "R".repeat(36)].join("");
  writeFileSync(join(candidate, "raw-push-secret.txt"), Buffer.from(`${rawPushSecret}\n`, "utf16le"));
  runGit(["add", "raw-push-secret.txt"], candidate);
  runGit(["commit", "-m", "Unreferenced secret fixture"], candidate);
  const danglingCommit = runGit(["rev-parse", "HEAD"], candidate).trim();
  runGit(["reset", "--hard", originalHead], candidate);
  const rawPushBlocked = runScanner(
    candidate,
    ["--pre-push-updates"],
    JSON.stringify([{
      localRef: "refs/heads/raw-secret",
      localOid: danglingCommit,
      remoteRef: "refs/heads/main",
      remoteOid: "0".repeat(40),
    }]),
  );
  assert(rawPushBlocked.status !== 0, "a secret in an unreferenced pushed commit was not blocked");
  assert(rawPushBlocked.stderr.includes("github-token"), "the exact pushed object did not reach the secret detector");
  assert(!rawPushBlocked.stderr.includes(rawPushSecret), "failure output leaked the raw-push credential");

  const historySecret = ["hf", "_", "Q".repeat(32)].join("");
  writeFileSync(join(candidate, "history-fixture.txt"), "commit message detector fixture\n", "utf8");
  runGit(["add", "history-fixture.txt"], candidate);
  runGit(["commit", "-m", `fixture ${historySecret}`], candidate);
  const historyBlocked = runScanner(candidate);
  assert(historyBlocked.status !== 0, "a credential in a commit message was not blocked");
  assert(historyBlocked.stderr.includes("hugging-face-token"), "commit-message detector did not report the provider family");
  assert(!historyBlocked.stderr.includes(historySecret), "failure output leaked a credential from commit history");

  const deletedUtf16Secret = ["npm", "_", "Y".repeat(36)].join("");
  writeFileSync(join(candidate, "removed-utf16-note.txt"), Buffer.from(`${deletedUtf16Secret}\n`, "utf16le"));
  runGit(["add", "removed-utf16-note.txt"], candidate);
  runGit(["commit", "-m", "Add UTF-16 history fixture"], candidate);
  runGit(["rm", "removed-utf16-note.txt"], candidate);
  runGit(["commit", "-m", "Remove UTF-16 history fixture"], candidate);
  const deletedUtf16Blocked = runScanner(candidate);
  assert(deletedUtf16Blocked.status !== 0, "a deleted UTF-16 credential in reachable history was not blocked");
  assert(deletedUtf16Blocked.stderr.includes("npm-token"), "historical UTF-16 bytes did not reach the provider detector");
  assert(!deletedUtf16Blocked.stderr.includes(deletedUtf16Secret), "failure output leaked the deleted UTF-16 credential");

  const metadataSecret = ["ghp", "_", "M".repeat(36)].join("");
  runGit(["config", "user.name", metadataSecret], candidate);
  runGit(["commit", "--allow-empty", "-m", "Safe metadata fixture"], candidate);
  const metadataBlocked = runScanner(candidate);
  assert(metadataBlocked.status !== 0, "a credential in a raw commit author header was not blocked");
  assert(metadataBlocked.stderr.includes("github-token"), "raw commit metadata did not reach the provider detector");
  assert(!metadataBlocked.stderr.includes(metadataSecret), "failure output leaked a credential from commit metadata");

  console.log("Secret scan self-test passed: worktree, binary, commit metadata, deleted-history, raw-push and Git-environment bypasses blocked with redacted output.");
} finally {
  for (const directory of encodedCandidates) rmSync(directory, { recursive: true, force: true });
  rmSync(candidate, { recursive: true, force: true });
  rmSync(redirectedCandidate, { recursive: true, force: true });
}

function runScanner(cwd, args = [], input = undefined, extraEnvironment = {}) {
  return spawnSync(process.execPath, [scanner, ...args], {
    cwd,
    encoding: "utf8",
    windowsHide: true,
    env: { ...process.env, ...extraEnvironment },
    input,
  });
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
