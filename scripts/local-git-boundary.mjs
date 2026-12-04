import { execFileSync } from "node:child_process";
import {
  existsSync,
  lstatSync,
  realpathSync,
  statSync,
} from "node:fs";
import {
  delimiter,
  dirname,
  extname,
  isAbsolute,
  join,
  resolve,
} from "node:path";

export function sanitizedChildEnvironment(source = process.env) {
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
// spellings as text can call one folder two folders, or two folders one. Ask the
// filesystem instead: same volume, same entry. An identity we cannot read counts as a
// mismatch for sameness and as inside for containment, so neither answer accepts more
// than the text comparison accepted.
function filesystemIdentity(targetPath) {
  try {
    const target = statSync(targetPath, { bigint: true });
    if (target.ino === 0n) return null;
    return `${String(target.dev)}:${String(target.ino)}`;
  } catch {
    return null;
  }
}

function isSameDirectory(left, right) {
  if (left === right) return true;
  const leftIdentity = filesystemIdentity(left);
  return leftIdentity !== null && leftIdentity === filesystemIdentity(right);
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

export function createLocalGitBoundary(repositoryRoot) {
  const root = realpathSync(resolve(repositoryRoot));
  const gitMarker = join(root, ".git");
  const marker = lstatSync(gitMarker);
  if (marker.isSymbolicLink() || (!marker.isFile() && !marker.isDirectory())) {
    throw new Error("The intended repository has no plain Git metadata marker");
  }

  const executable = resolveExternalTool("git", root);
  const environment = {
    ...sanitizedChildEnvironment(),
    GIT_NO_LAZY_FETCH: "1",
    GIT_NO_REPLACE_OBJECTS: "1",
    GIT_OPTIONAL_LOCKS: "0",
    GIT_PAGER: "cat",
    GIT_TERMINAL_PROMPT: "0",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: process.platform === "win32" ? "NUL" : "/dev/null",
  };
  const hardenedArgs = (args) => [
    "--no-pager",
    "--no-replace-objects",
    `--git-dir=${gitMarker}`,
    `--work-tree=${root}`,
    "-c", "core.fsmonitor=false",
    "-c", "core.untrackedCache=false",
    "-c", "submodule.recurse=false",
    ...args,
  ];
  const run = (args) => execFileSync(executable, hardenedArgs(args), {
    cwd: root,
    encoding: "utf8",
    windowsHide: true,
    maxBuffer: 64 * 1024 * 1024,
    env: environment,
  });

  const top = run(["rev-parse", "--path-format=absolute", "--show-toplevel"]).trim();
  const common = run(["rev-parse", "--path-format=absolute", "--git-common-dir"]).trim();
  const inside = run(["rev-parse", "--is-inside-work-tree"]).trim();
  if (inside !== "true" || !isSameDirectory(realpathSync(top), root)) {
    throw new Error("Git did not resolve the intended repository worktree");
  }
  const commonDirectory = realpathSync(common);
  for (const untrustedMetadata of [
    join(commonDirectory, "objects", "info", "alternates"),
    join(commonDirectory, "info", "grafts"),
    join(commonDirectory, "shallow"),
  ]) {
    if (existsSync(untrustedMetadata)) {
      throw new Error("Git alternates, grafts, or shallow metadata are not accepted");
    }
  }
  if (run(["for-each-ref", "--format=%(refname)", "refs/replace"]).trim()) {
    throw new Error("Git replacement refs are not accepted");
  }

  return Object.freeze({ executable, root, commonDirectory, run });
}

function resolveExternalTool(name, rejectedRoot) {
  const pathKey = process.platform === "win32"
    ? Object.keys(process.env).find((key) => key.toLowerCase() === "path")
    : "PATH";
  const value = pathKey ? (process.env[pathKey] ?? "") : "";
  const names = process.platform === "win32" && !extname(name) ? [`${name}.exe`] : [name];
  for (const rawDirectory of value.split(delimiter)) {
    const directory = rawDirectory.trim().replace(/^"|"$/gu, "");
    if (!directory || !isAbsolute(directory)) continue;
    for (const candidateName of names) {
      try {
        const candidatePath = resolve(directory, candidateName);
        if (lstatSync(candidatePath).isSymbolicLink()) continue;
        const canonicalCandidate = realpathSync(candidatePath);
        const candidate = statSync(canonicalCandidate);
        if (candidate.isFile() && !isInsideDirectory(canonicalCandidate, rejectedRoot)) {
          return canonicalCandidate;
        }
      } catch {
        // Keep searching absolute PATH entries outside the repository.
      }
    }
  }
  throw new Error(`Trusted ${name} executable was not found outside the repository`);
}
