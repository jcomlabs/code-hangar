import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";

const root = process.cwd();
const argumentsList = process.argv.slice(2);
if (argumentsList.some((argument) => argument !== "--static-only") || argumentsList.length > 1) {
  throw new Error("Usage: node scripts/check-no-outbound-deps.mjs [--static-only]");
}
const staticOnly = argumentsList.includes("--static-only");

const deniedManifestDeps = new Set([
  "axios",
  "got",
  "node-fetch",
  "undici",
  "ky",
  "reqwest",
  "hyper",
  "native-tls",
  "openssl",
  "ureq",
  "hf-hub",
  "isahc",
  "surf",
  "hickory-resolver",
  "trust-dns-resolver",
  "tauri-plugin-updater",
  "@tauri-apps/plugin-updater",
  "sentry"
]);

// Transport/TLS packages that may arrive transitively below an HTTP client.
// The local stdio MCP connector is stricter than the desktop Connector: none
// of these may occur anywhere in its resolved Cargo tree. SQLCipher's
// `openssl-sys`/`openssl-src` remain separately allowlisted for encryption at
// rest and are not network clients.
const outboundTransportTreeDeps = new Set([
  ...deniedManifestDeps,
  "h2",
  "hyper-rustls",
  "hyper-tls",
  "hyper-util",
  "rustls",
  "rustls-native-certs",
  "rustls-webpki",
  "schannel",
  "tokio-native-tls",
  "tokio-rustls",
  "webpki-roots"
]);

// Allowed only as transitive dependencies of SQLCipher for local database
// encryption at rest. They must not be declared directly in Code Hangar
// manifests and do not permit TLS, HTTP, fetch, telemetry, or package access.
const sqlCipherAtRestCryptoDeps = new Set([
  "openssl-sys",
  "openssl-src"
]);

// The desktop AI Connector edition's outbound HTTP client. Permitted to be DECLARED only in
// the desktop-only `hangar-ai` crate, which neither the base build nor the local stdio MCP
// connector links. Every other denied crate (openssl, updater, sentry, …) stays forbidden.
const aiCrateManifest = path.normalize("crates/hangar-ai/Cargo.toml");
const aiCrateAllowedNetworkDeps = new Set(["reqwest"]);
const cliManifest = path.normalize("apps/cli/Cargo.toml");
const cliRequiredNormalDeps = new Set([
  "hangar-agent",
  "hangar-credentials",
  "serde",
  "serde_json"
]);
const cliAllowedNormalDeps = new Set([
  ...cliRequiredNormalDeps,
  // The transport and credential crates own the Windows boundary. Keep this
  // allowance narrow for descriptor/path checks that cannot be expressed by
  // either shared crate; all direct OS transport entry points are still
  // rejected by check-direct-outbound.mjs.
  "windows-sys"
]);
const cliForbiddenAuthorityDeps = new Set([
  "hangar-api",
  "hangar-db",
  "hangar-mutation",
  "hangar-ai",
  "hangar-mcp",
  "hangar-appconfig",
  "code-hangar-mcp"
]);

const manifestNames = ["package.json", "Cargo.toml"];

function walk(dir, acc = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if ([".git", ".local", "node_modules", "target", "dist"].includes(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, acc);
    else if (manifestNames.includes(entry.name)) acc.push(full);
  }
  return acc;
}

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, "utf8"));
}

function getPackageDeps(pkg) {
  return [
    ...Object.keys(pkg.dependencies ?? {}),
    ...Object.keys(pkg.devDependencies ?? {}),
    ...Object.keys(pkg.optionalDependencies ?? {})
  ];
}

function checkPackage(file) {
  const pkg = readJson(file);
  const bad = getPackageDeps(pkg).filter((dep) => deniedManifestDeps.has(dep));
  if (bad.length > 0) {
    throw new Error(`${path.relative(root, file)} contains outbound/network dependency: ${bad.join(", ")}`);
  }
}

function cargoDependencyEntries(text) {
  const entries = [];
  let table = "";
  for (const line of text.split(/\r?\n/)) {
    const header = /^\s*\[(.+)]\s*$/.exec(line);
    if (header) {
      table = header[1];
      continue;
    }
    if (!/dependencies$/.test(table)) continue;
    const dependency = /^\s*([A-Za-z0-9_-]+)(?:\.workspace)?\s*=/.exec(line)?.[1];
    if (dependency) entries.push({ table, dependency, line });
  }
  return entries;
}

function checkCliManifest(text, rel) {
  if (!/^name\s*=\s*"code-hangar-cli"\s*$/m.test(text)) {
    throw new Error(`${rel} must declare package name 'code-hangar-cli'.`);
  }
  if (!/\[\[bin]]\s*[\s\S]*?^name\s*=\s*"code-hangar"\s*$/m.test(text)) {
    throw new Error(`${rel} must declare the exact Connector CLI binary name 'code-hangar'.`);
  }
  const entries = cargoDependencyEntries(text);
  const normal = entries.filter(({ table }) => table === "dependencies" || /^target\..+\.dependencies$/.test(table));
  const build = entries.filter(({ table }) => table === "build-dependencies" || /^target\..+\.build-dependencies$/.test(table));
  if (build.length > 0) {
    throw new Error(`${rel} may not execute build dependencies: ${build.map(({ dependency }) => dependency).join(", ")}`);
  }
  const unexpected = normal
    .map(({ dependency }) => dependency)
    .filter((dependency) => !cliAllowedNormalDeps.has(dependency));
  if (unexpected.length > 0) {
    throw new Error(
      `${rel} may depend only on the local broker, Credential Manager, JSON and minimal Windows APIs; found: ${[...new Set(unexpected)].join(", ")}`
    );
  }
  const missing = [...cliRequiredNormalDeps].filter(
    (dependency) => !normal.some((entry) => entry.dependency === dependency)
  );
  if (missing.length > 0) {
    throw new Error(`${rel} is missing required broker-only dependencies: ${missing.join(", ")}`);
  }
  const forbiddenAnywhere = entries
    .map(({ dependency }) => dependency)
    .filter((dependency) => cliForbiddenAuthorityDeps.has(dependency));
  if (forbiddenAnywhere.length > 0) {
    throw new Error(
      `${rel} may not link an authority, database, mutation, AI or MCP crate in any dependency lane: ${[...new Set(forbiddenAnywhere)].join(", ")}`
    );
  }
  const hangarAgentLine = normal.find(({ dependency }) => dependency === "hangar-agent")?.line ?? "";
  if (!/features\s*=\s*\[[^\]]*"agent_automation"/.test(hangarAgentLine)) {
    throw new Error(`${rel} must enable hangar-agent's Connector-only agent_automation feature explicitly.`);
  }
  if (!/path\s*=\s*"\.\.\/\.\.\/crates\/hangar-agent"/.test(hangarAgentLine)) {
    throw new Error(`${rel} must bind hangar-agent to the reviewed local workspace crate.`);
  }
  const credentialsLine = normal.find(({ dependency }) => dependency === "hangar-credentials")?.line ?? "";
  if (!/path\s*=\s*"\.\.\/\.\.\/crates\/hangar-credentials"/.test(credentialsLine)) {
    throw new Error(`${rel} must bind hangar-credentials to the reviewed local workspace crate.`);
  }
  for (const dependency of ["serde", "serde_json"]) {
    const line = normal.find((entry) => entry.dependency === dependency)?.line ?? "";
    if (!new RegExp(`^\\s*${dependency}\\.workspace\\s*=\\s*true\\s*$`).test(line)) {
      throw new Error(`${rel} must inherit ${dependency} from the pinned workspace dependency set.`);
    }
  }
}

function checkCliSyntheticHarness(sources, label) {
  const normalize = (text) => text.replace(/\r\n/g, "\n");
  const manifest = normalize(sources.manifest);
  const descriptor = normalize(sources.descriptor);
  const broker = normalize(sources.broker);
  const wrapper = normalize(sources.wrapper);
  const apiManifest = normalize(sources.apiManifest);

  if (!/^synthetic-e2e\s*=\s*\[\]\s*$/m.test(manifest)) {
    throw new Error(`${label}: the CLI synthetic-e2e feature must stay empty and inert by itself.`);
  }
  const featureCfgs = [...descriptor.matchAll(/#\[cfg\([^\n]*feature\s*=\s*"synthetic-e2e"[^\n]*\)\]/g)]
    .concat([...broker.matchAll(/#\[cfg\([^\n]*feature\s*=\s*"synthetic-e2e"[^\n]*\)\]/g)]);
  if (featureCfgs.length === 0 || featureCfgs.some((match) => !match[0].includes("debug_assertions"))) {
    throw new Error(`${label}: every CLI synthetic hook must also require debug_assertions.`);
  }
  if (!/#\[cfg\(all\(windows,\s*feature\s*=\s*"synthetic-e2e",\s*debug_assertions\)\)\]\s*pub\(crate\) fn synthetic_e2e_credential/.test(descriptor)) {
    throw new Error(`${label}: the synthetic credential entry point lost its Windows debug-only guard.`);
  }
  if (!/#\[cfg\(all\(feature\s*=\s*"synthetic-e2e",\s*debug_assertions\)\)\]\s*fn synthetic_e2e_app_data/.test(descriptor)) {
    throw new Error(`${label}: the synthetic AppData override lost its debug-only guard.`);
  }
  if ((descriptor.match(/CODE_HANGAR_CLI_SYNTHETIC_E2E_APPDATA/g) ?? []).length !== 1) {
    throw new Error(`${label}: the synthetic AppData environment switch must have one reviewed read site.`);
  }
  if (!/#\[cfg\(all\(windows,\s*feature\s*=\s*"synthetic-e2e",\s*debug_assertions\)\)\]\s*if let Some\(token\) = descriptor::synthetic_e2e_credential/.test(broker)) {
    throw new Error(`${label}: fake-vault seeding lost its Windows debug-only guard.`);
  }
  if ((broker.match(/vault::fake_vault_put/g) ?? []).length !== 1) {
    throw new Error(`${label}: fake-vault seeding must have one reviewed call site.`);
  }
  if (!/#\[cfg\(debug_assertions\)\]\s*fn main\(\)/.test(wrapper)
      || !/#\[cfg\(not\(debug_assertions\)\)\]\s*fn main\(\)\s*\{\s*std::process::exit\(70\);\s*\}/.test(wrapper)) {
    throw new Error(`${label}: the synthetic child must be an exit-70 inert wrapper in every release build.`);
  }
  if (!/^synthetic_cli_e2e\s*=\s*\["agent_automation",\s*"dep:code-hangar-cli",\s*"code-hangar-cli\/synthetic-e2e"\]\s*$/m.test(apiManifest)
      || !/name\s*=\s*"code-hangar-synthetic-e2e-child"[\s\S]*?required-features\s*=\s*\["synthetic_cli_e2e"\]/.test(apiManifest)) {
    throw new Error(`${label}: the authoritative synthetic child must remain feature-gated in hangar-api.`);
  }
}

// Mutation fixtures keep the narrow CLI manifest parser honest. These are
// in-memory only and never weaken the checks applied to the real manifest.
{
  const fixture = `[package]\nname = "code-hangar-cli"\n\n[[bin]]\nname = "code-hangar"\npath = "src/main.rs"\n\n[dependencies]\nhangar-agent = { path = "../../crates/hangar-agent", features = ["agent_automation"] }\nhangar-credentials = { path = "../../crates/hangar-credentials" }\nserde.workspace = true\nserde_json.workspace = true\n\n[target.'cfg(windows)'.dependencies]\nwindows-sys.workspace = true\n`;
  checkCliManifest(fixture, "CLI manifest self-test");
  const mustReject = (source, expected) => {
    let message = "";
    try {
      checkCliManifest(source, "CLI manifest self-test");
    } catch (error) {
      message = error instanceof Error ? error.message : String(error);
    }
    if (!message.includes(expected)) {
      throw new Error(`The CLI manifest guard did not reject its '${expected}' mutation fixture.`);
    }
  };
  mustReject(fixture.replace('name = "code-hangar"', 'name = "code-hangar-admin"'), "binary name");
  mustReject(fixture.replace(', features = ["agent_automation"]', ""), "agent_automation");
  mustReject(fixture.replace('path = "../../crates/hangar-agent"', 'version = "0.1.3"'), "reviewed local workspace crate");
  mustReject(fixture.replace('path = "../../crates/hangar-credentials"', 'version = "0.1.3"'), "reviewed local workspace crate");
  mustReject(fixture.replace("serde.workspace = true", 'serde = "1"'), "pinned workspace dependency set");
  mustReject(fixture.replace("serde_json.workspace = true", "hangar-api = { path = \"../../crates/hangar-api\" }"), "may depend only");
  mustReject(fixture.replace("hangar-credentials = { path = \"../../crates/hangar-credentials\" }\n", ""), "missing required");
  mustReject(`${fixture}\n[build-dependencies]\nserde.workspace = true\n`, "may not execute build dependencies");
  mustReject(`${fixture}\n[dev-dependencies]\nhangar-db = { path = "../../crates/hangar-db" }\n`, "may not link an authority");
}

function stripTomlComment(line) {
  let quote = null;
  let escaped = false;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (quote === '"') {
      if (escaped) escaped = false;
      else if (ch === "\\") escaped = true;
      else if (ch === '"') quote = null;
    } else if (quote === "'") {
      if (ch === "'") quote = null;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === "#") {
      return line.slice(0, i);
    }
  }
  return line;
}

function unquoteTomlKey(raw) {
  const trimmed = raw.trim();
  if (
    (trimmed.startsWith('"') && trimmed.endsWith('"')) ||
    (trimmed.startsWith("'") && trimmed.endsWith("'"))
  ) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

function declaredCargoDeps(text) {
  const deps = new Set();
  let tableKind = null; // "table" | "dotted" | null
  const depSection = /^(?:(?:workspace|target\.[^.]+(?:\.[^.]+)*)\.)?(?:dependencies|dev-dependencies|build-dependencies)$/;
  const dottedDepSection = /^(?:(?:workspace|target\.[^.]+(?:\.[^.]+)*)\.)?(?:dependencies|dev-dependencies|build-dependencies)\.((?:"[^"]+"|'[^']+'|[A-Za-z0-9_-]+))$/;

  for (const rawLine of text.split(/\r?\n/)) {
    const line = stripTomlComment(rawLine).trim();
    if (!line) continue;
    if (/^\[\[[^\]]+]]$/.test(line)) {
      tableKind = null;
      continue;
    }
    const header = /^\[([^\]]+)]$/.exec(line);
    if (header) {
      const table = header[1].trim();
      const dotted = dottedDepSection.exec(table);
      if (dotted) {
        deps.add(unquoteTomlKey(dotted[1]));
        tableKind = "dotted";
      } else if (depSection.test(table)) {
        tableKind = "table";
      } else {
        tableKind = null;
      }
      continue;
    }
    if (tableKind === "dotted") {
      const renamed = /^package\s*=\s*(?:"([^"]+)"|'([^']+)')/.exec(line);
      if (renamed) {
        deps.add(renamed[1] ?? renamed[2]);
      }
      continue;
    }
    if (tableKind === "table") {
      const eqIndex = line.indexOf("=");
      if (eqIndex < 0) continue;
      const lhs = line.slice(0, eqIndex).trim();
      const rhs = line.slice(eqIndex + 1);
      const entry = /^((?:"[^"]+"|'[^']+'|[A-Za-z0-9_-]+))(?:\.[A-Za-z0-9_-]+)*$/.exec(lhs);
      if (!entry) continue;
      deps.add(unquoteTomlKey(entry[1]));
      if (/\.package$/.test(lhs)) {
        const directPkg = /^\s*(?:"([^"]+)"|'([^']+)')/.exec(rhs);
        if (directPkg) deps.add(directPkg[1] ?? directPkg[2]);
      } else {
        const inlinePkg = /\bpackage\s*=\s*(?:"([^"]+)"|'([^']+)')/.exec(rhs);
        if (inlinePkg) deps.add(inlinePkg[1] ?? inlinePkg[2]);
      }
    }
  }
  return deps;
}

function checkCargoSource(text, rel) {
  const declared = declaredCargoDeps(text);
  let bad = [...deniedManifestDeps].filter((dep) => declared.has(dep));
  if (rel === aiCrateManifest) {
    bad = bad.filter((dep) => !aiCrateAllowedNetworkDeps.has(dep));
  }
  if (bad.length > 0) {
    throw new Error(`${rel} contains outbound/network crate: ${bad.join(", ")}`);
  }
  const directCrypto = [...sqlCipherAtRestCryptoDeps].filter((dep) => declared.has(dep));
  if (directCrypto.length > 0) {
    throw new Error(`${rel} declares SQLCipher crypto crate directly; keep ${directCrypto.join(", ")} transitive via rusqlite/libsqlite3-sys.`);
  }
  if (rel === cliManifest) checkCliManifest(text, rel);
}

function checkCargo(file) {
  const rel = path.normalize(path.relative(root, file));
  const text = fs.readFileSync(file, "utf8");
  checkCargoSource(text, rel);
}

// Self-tests for renamed dependencies and dotted dependency tables in Cargo manifests.
{
  checkCargoSource('[package]\nname = "clean"\n\n[dependencies]\nserde = "1"\n', "self-test/Cargo.toml");
  const mustRejectCargo = (source, expected) => {
    let message = "";
    try {
      checkCargoSource(source, "self-test/Cargo.toml");
    } catch (error) {
      message = error instanceof Error ? error.message : String(error);
    }
    if (!message.includes(expected)) {
      throw new Error(`The Cargo manifest guard did not reject '${expected}' in self-test fixture.`);
    }
  };
  mustRejectCargo('[dependencies]\nhttp_client = { package = "reqwest", version = "0.12" }\n', "reqwest");
  mustRejectCargo('[dependencies]\nhttp_client.package = "reqwest"\n', "reqwest");
  mustRejectCargo('[dependencies.reqwest]\nversion = "0.12"\n', "reqwest");
  mustRejectCargo('[dependencies.http_client]\npackage = "reqwest"\nversion = "0.12"\n', "reqwest");
  mustRejectCargo('[build-dependencies]\nreqwest = "0.12"\n', "reqwest");
  mustRejectCargo('[build-dependencies.reqwest]\nversion = "0.12"\n', "reqwest");
  mustRejectCargo('[dev-dependencies.reqwest]\nversion = "0.12"\n', "reqwest");
  mustRejectCargo('[workspace.dependencies]\nreqwest = "0.12"\n', "reqwest");
  mustRejectCargo('[workspace.dependencies.reqwest]\nversion = "0.12"\n', "reqwest");
  mustRejectCargo("[target.'cfg(windows)'.dependencies.reqwest]\nversion = \"0.12\"\n", "reqwest");
  mustRejectCargo('[dependencies]\nssl = { package = "openssl-sys", version = "0.9" }\n', "openssl-sys");
}

for (const file of walk(root)) {
  if (file.endsWith("package.json")) checkPackage(file);
  if (file.endsWith("Cargo.toml")) checkCargo(file);
}
if (!fs.existsSync(path.join(root, cliManifest))) {
  throw new Error(`${cliManifest} is missing; the Connector CLI boundary cannot be verified.`);
}
const workspaceManifest = fs.readFileSync(path.join(root, "Cargo.toml"), "utf8");
if (!/^\s*"apps\/cli",?\s*$/m.test(workspaceManifest)) {
  throw new Error("The Connector CLI must be an explicit Cargo workspace member.");
}
const cliSyntheticSources = {
  manifest: fs.readFileSync(path.join(root, "apps/cli/Cargo.toml"), "utf8"),
  descriptor: fs.readFileSync(path.join(root, "apps/cli/src/descriptor.rs"), "utf8"),
  broker: fs.readFileSync(path.join(root, "apps/cli/src/broker.rs"), "utf8"),
  wrapper: fs.readFileSync(
    path.join(root, "crates/hangar-api/src/bin/code-hangar-synthetic-e2e-child.rs"),
    "utf8"
  ),
  apiManifest: fs.readFileSync(path.join(root, "crates/hangar-api/Cargo.toml"), "utf8")
};
checkCliSyntheticHarness(cliSyntheticSources, "Connector CLI synthetic harness");
for (const [name, mutate] of [
  ["broker debug guard", (sources) => ({
    ...sources,
    broker: sources.broker.replace('feature = "synthetic-e2e", debug_assertions', 'feature = "synthetic-e2e"')
  })],
  ["descriptor debug guard", (sources) => ({
    ...sources,
    descriptor: sources.descriptor.replace('feature = "synthetic-e2e", debug_assertions', 'feature = "synthetic-e2e"')
  })],
  ["release wrapper", (sources) => ({
    ...sources,
    wrapper: sources.wrapper.replace("#[cfg(not(debug_assertions))]", "#[cfg(debug_assertions)]")
  })],
  ["empty CLI feature", (sources) => ({
    ...sources,
    manifest: sources.manifest.replace("synthetic-e2e = []", 'synthetic-e2e = ["hangar-agent/agent_automation"]')
  })]
]) {
  let rejected = false;
  try {
    checkCliSyntheticHarness(mutate(cliSyntheticSources), `synthetic harness mutation ${name}`);
  } catch {
    rejected = true;
  }
  if (!rejected) {
    throw new Error(`The synthetic harness guard accepted its '${name}' mutation fixture.`);
  }
}

// CV-7: a test that links hangar-api in a release build has no Windows-question guard. Only
// hangar-api's own unit tests stop before a real Windows question there (`cfg!(test)` in
// native_question.rs); every other test binary relies on hangar-core's debug-only test-binary
// check. So every test target of a workspace package whose tests link hangar-api (directly,
// through a dev-dependency, or through another workspace package such as hangar-mcp) must
// refuse a release build (`compile_error!` under `cfg(all(test, not(debug_assertions)))`) or
// compile to nothing outside debug builds (an inner `#![cfg(...)]` that requires
// `debug_assertions`). This check lives here, not in a Rust test inside hangar-api, because it
// names the connector packages and hangar-api is in the base build.
const releaseTestGuardPattern = /#\[cfg\(all\(test,\s*not\(debug_assertions\)\)\)\]\s*compile_error!\(/;

// A Rust `cfg(...)` predicate, parsed: { name, value } or { name, args }.
function parseCfgPredicate(text) {
  let at = 0;
  const skip = () => {
    while (at < text.length && /\s/.test(text[at])) at += 1;
  };
  const predicate = () => {
    skip();
    const name = /^[A-Za-z_][A-Za-z0-9_]*/.exec(text.slice(at))?.[0];
    if (!name) throw new Error(`unreadable cfg: ${text}`);
    at += name.length;
    skip();
    if (text[at] === "=") {
      at += 1;
      skip();
      const value = /^"(?:[^"\\]|\\.)*"/.exec(text.slice(at))?.[0];
      if (!value) throw new Error(`unreadable cfg value: ${text}`);
      at += value.length;
      return { name, value };
    }
    if (text[at] !== "(") return { name };
    at += 1;
    const args = [];
    skip();
    while (text[at] !== ")") {
      args.push(predicate());
      skip();
      if (text[at] === ",") {
        at += 1;
        skip();
      } else if (text[at] !== ")") {
        throw new Error(`unreadable cfg list: ${text}`);
      }
    }
    at += 1;
    return { name, args };
  };
  const parsed = predicate();
  skip();
  if (at !== text.length) throw new Error(`unreadable cfg tail: ${text}`);
  return parsed;
}

// Whether a cfg predicate can only hold in a build with debug assertions.
function cfgRequiresDebugAssertions(node) {
  if (node.name === "debug_assertions") return !node.args && node.value === undefined;
  if (node.name === "all") return (node.args ?? []).some(cfgRequiresDebugAssertions);
  if (node.name === "any") return (node.args ?? []).length > 0 && node.args.every(cfgRequiresDebugAssertions);
  return false; // not(...), and any other predicate, can hold in a release build
}

// The crate-level `#![cfg(...)]` predicates at the head of a Rust file (before its first item).
function innerCfgPredicates(text) {
  const predicates = [];
  let at = 0;
  for (;;) {
    while (at < text.length && /\s/.test(text[at])) at += 1;
    if (text.startsWith("//", at)) {
      const end = text.indexOf("\n", at);
      at = end < 0 ? text.length : end + 1;
      continue;
    }
    if (text.startsWith("/*", at)) {
      const end = text.indexOf("*/", at + 2);
      if (end < 0) return predicates;
      at = end + 2;
      continue;
    }
    if (!text.startsWith("#![", at)) return predicates;
    let depth = 0;
    let end = at + 2;
    for (; end < text.length; end += 1) {
      if (text[end] === "[") depth += 1;
      if (text[end] === "]") {
        depth -= 1;
        if (depth === 0) break;
      }
    }
    const attribute = text.slice(at + 3, end).trim();
    const cfg = /^cfg\s*\(([\s\S]*)\)$/.exec(attribute);
    if (cfg) predicates.push(parseCfgPredicate(cfg[1]));
    at = end + 1;
  }
}

// A Rust file with its comments (line, block, nested block) and the contents of its string
// literals (plain, byte, raw) blanked out, so a guard that is only commented out or quoted
// never counts. Newlines are kept; char literals and lifetimes are left as they are.
function rustCodeOnly(text) {
  let out = "";
  let at = 0;
  const blank = (from, to) => text.slice(from, to).replace(/[^\n]/g, " ");
  while (at < text.length) {
    if (text.startsWith("//", at)) {
      const end = text.indexOf("\n", at);
      const stop = end < 0 ? text.length : end;
      out += blank(at, stop);
      at = stop;
      continue;
    }
    if (text.startsWith("/*", at)) {
      let depth = 0;
      let end = at;
      while (end < text.length) {
        if (text.startsWith("/*", end)) {
          depth += 1;
          end += 2;
        } else if (text.startsWith("*/", end)) {
          depth -= 1;
          end += 2;
          if (depth === 0) break;
        } else {
          end += 1;
        }
      }
      out += blank(at, end);
      at = end;
      continue;
    }
    const raw = /^b?r(#*)"/.exec(text.slice(at, at + 260));
    const startsIdentifier = at > 0 && /[A-Za-z0-9_]/.test(text[at - 1]);
    if (raw && !startsIdentifier) {
      const contentStart = at + raw[0].length;
      const close = `"${raw[1]}`;
      const found = text.indexOf(close, contentStart);
      const contentEnd = found < 0 ? text.length : found;
      const stop = found < 0 ? text.length : found + close.length;
      out += text.slice(at, contentStart) + blank(contentStart, contentEnd) + text.slice(contentEnd, stop);
      at = stop;
      continue;
    }
    if (text[at] === '"') {
      let end = at + 1;
      while (end < text.length && text[end] !== '"') end += text[end] === "\\" ? 2 : 1;
      const stop = Math.min(end + 1, text.length);
      out += `"${blank(at + 1, Math.min(end, text.length))}${end < text.length ? '"' : ""}`;
      at = stop;
      continue;
    }
    if (text[at] === "'") {
      // A char literal ('"', '\'', '\u{22}'), copied whole so its quote opens no string;
      // anything else is a lifetime or label.
      const literal = /^'(?:\\(?:u\{[0-9A-Fa-f]{1,6}\}|x[0-9A-Fa-f]{2}|.)|[^\\'\n])'/.exec(text.slice(at, at + 12));
      if (literal) {
        out += literal[0];
        at += literal[0].length;
        continue;
      }
    }
    out += text[at];
    at += 1;
  }
  return out;
}

// Whether `code` (from rustCodeOnly) has the release-test guard as an item of the file itself:
// at brace depth 0 (not inside a module or function that a feature can leave out) and with no
// other outer attribute stacked on it (such as a `#[cfg(feature = "x")]` that drops it).
function hasTopLevelReleaseTestGuard(code) {
  const depthAt = [];
  let depth = 0;
  for (let at = 0; at < code.length; at += 1) {
    if (code[at] === "'") {
      // A char literal such as '{' never opens a block.
      const literal = /^'(?:\\(?:u\{[0-9A-Fa-f]{1,6}\}|x[0-9A-Fa-f]{2}|.)|[^\\'\n])'/.exec(code.slice(at, at + 12));
      if (literal) {
        for (let k = 0; k < literal[0].length; k += 1) depthAt.push(depth);
        at += literal[0].length - 1;
        continue;
      }
    }
    depthAt.push(depth);
    if (code[at] === "{") depth += 1;
    else if (code[at] === "}") depth = Math.max(0, depth - 1);
  }
  const pattern = new RegExp(releaseTestGuardPattern.source, "g");
  for (const match of code.matchAll(pattern)) {
    if (depthAt[match.index] !== 0) continue;
    const before = code.slice(0, match.index).trimEnd();
    if (before.endsWith("]")) {
      let open = 0;
      let at = before.length - 1;
      for (; at >= 0; at -= 1) {
        if (before[at] === "]") open += 1;
        else if (before[at] === "[") {
          open -= 1;
          if (open === 0) break;
        }
      }
      // An outer attribute (`#[...]`) right before the guard applies to it; an inner one
      // (`#![...]`) applies to the file.
      if (at > 0 && before[at - 1] === "#") continue;
    }
    return true;
  }
  return false;
}

// Whether a test harness file refuses a release test build or compiles to nothing in one.
function harnessRefusesReleaseTests(text) {
  if (hasTopLevelReleaseTestGuard(rustCodeOnly(text))) return true;
  return innerCfgPredicates(text).some(cfgRequiresDebugAssertions);
}

// [package] name, dependency names by kind, and explicit target sections of a manifest.
function cargoManifestFacts(text) {
  const facts = { name: null, normal: [], dev: [], targets: [], auto: { bins: true, tests: true, benches: true } };
  let table = "";
  let target = null;
  for (const line of text.split(/\r?\n/)) {
    const arrayHeader = /^\s*\[\[([^\]]+)]]\s*$/.exec(line);
    const header = /^\s*\[([^\]]+)]\s*$/.exec(line);
    if (arrayHeader) {
      const kind = arrayHeader[1].trim();
      table = `[[${kind}]]`;
      target = ["bin", "test", "bench"].includes(kind) ? { kind, path: null, test: true } : null;
      if (target) facts.targets.push(target);
      else target = { kind, path: null, test: false, ignored: true };
      continue;
    }
    if (header) {
      table = header[1].trim();
      target = null;
      const dottedDependency = /^(?:target\.[^.]+(?:\.[^.]+)*\.)?(dependencies|dev-dependencies)\.([A-Za-z0-9_-]+)$/.exec(table);
      if (dottedDependency) {
        (dottedDependency[1] === "dev-dependencies" ? facts.dev : facts.normal).push(dottedDependency[2]);
      }
      continue;
    }
    if (target?.ignored) continue;
    if (target) {
      const targetPath = /^\s*path\s*=\s*"([^"]+)"/.exec(line)?.[1];
      if (targetPath) target.path = targetPath;
      if (/^\s*test\s*=\s*false\b/.test(line)) target.test = false;
      continue;
    }
    if (table === "package") {
      const name = /^\s*name\s*=\s*"([^"]+)"/.exec(line)?.[1];
      if (name) facts.name = name;
      for (const [key, flag] of [["autobins", "bins"], ["autotests", "tests"], ["autobenches", "benches"]]) {
        if (new RegExp(`^\\s*${key}\\s*=\\s*false\\b`).test(line)) facts.auto[flag] = false;
      }
      continue;
    }
    const kind = /(^|\.)dev-dependencies$/.test(table) ? "dev" : /(^|\.)dependencies$/.test(table) && !/build-dependencies$/.test(table) ? "normal" : null;
    if (!kind) continue;
    const entry = /^\s*([A-Za-z0-9_-]+)(?:\.workspace)?\s*=(.*)$/.exec(line);
    if (!entry) continue;
    const renamed = /\bpackage\s*=\s*"([^"]+)"/.exec(entry[2])?.[1];
    facts[kind].push(renamed ?? entry[1]);
  }
  return facts;
}

// Every test-built target file of one package: lib, bins, tests and benches (auto-discovered
// and declared), minus targets declared with `test = false`.
function packageTestHarnesses(dir, facts, io, includeLib) {
  const files = new Set();
  const skipped = new Set(facts.targets.filter((target) => !target.test && target.path).map((target) => path.join(dir, target.path)));
  const add = (file) => {
    if (io.isFile(file) && !skipped.has(file)) files.add(file);
  };
  const addFolder = (folder) => {
    for (const entry of io.list(folder)) {
      const full = path.join(folder, entry);
      if (entry.endsWith(".rs")) add(full);
      else add(path.join(full, "main.rs"));
    }
  };
  if (includeLib) add(path.join(dir, "src", "lib.rs"));
  if (facts.auto.bins) {
    add(path.join(dir, "src", "main.rs"));
    addFolder(path.join(dir, "src", "bin"));
  }
  if (facts.auto.tests) addFolder(path.join(dir, "tests"));
  if (facts.auto.benches) addFolder(path.join(dir, "benches"));
  for (const target of facts.targets) {
    if (target.test && target.path) add(path.join(dir, target.path));
  }
  return [...files];
}

// The packages whose tests link hangar-api, and every harness of theirs without the guard.
function releaseTestGuardProblems(members, io) {
  const packages = members.map((dir) => ({ dir, facts: cargoManifestFacts(io.read(path.join(dir, "Cargo.toml"))) }));
  const byName = new Map(packages.map((entry) => [entry.facts.name, entry]));
  const links = new Map();
  const linksNormally = (name, seen = new Set()) => {
    if (name === "hangar-api") return true;
    if (links.has(name)) return links.get(name);
    const entry = byName.get(name);
    if (!entry || seen.has(name)) return false;
    seen.add(name);
    const result = entry.facts.normal.some((dependency) => linksNormally(dependency, seen));
    links.set(name, result);
    return result;
  };
  const dependents = [];
  const offenders = [];
  for (const { dir, facts } of packages) {
    const own = facts.name === "hangar-api";
    const testsLink = own || linksNormally(facts.name) || facts.dev.some((dependency) => linksNormally(dependency));
    if (!testsLink) continue;
    dependents.push(facts.name);
    // hangar-api's own unit tests are guarded by `cfg!(test)` in native_question.rs.
    for (const harness of packageTestHarnesses(dir, facts, io, !own)) {
      if (!harnessRefusesReleaseTests(io.read(harness))) offenders.push(path.relative(io.root, harness));
    }
  }
  return { dependents, offenders };
}

{
  const realIo = {
    root,
    read: (file) => fs.readFileSync(file, "utf8"),
    isFile: (file) => fs.existsSync(file) && fs.statSync(file).isFile(),
    list: (folder) => (fs.existsSync(folder) && fs.statSync(folder).isDirectory() ? fs.readdirSync(folder) : [])
  };
  const membersList = /members\s*=\s*\[([\s\S]*?)]/.exec(workspaceManifest)?.[1];
  if (!membersList) throw new Error("The workspace members list could not be read for the release-test guard check.");
  const members = [...membersList.matchAll(/"([^"]+)"/g)].map((match) => path.join(root, match[1]));
  const { dependents, offenders } = releaseTestGuardProblems(members, realIo);
  for (const expected of ["hangar-api", "code-hangar-desktop", "hangar-mcp", "code-hangar-mcp"]) {
    if (!dependents.includes(expected)) {
      throw new Error(`The release-test guard check no longer sees ${expected} linking hangar-api (found: ${dependents.join(", ")}); fix the check before trusting it.`);
    }
  }
  if (offenders.length > 0) {
    throw new Error(
      `These test targets link hangar-api but don't refuse a release test build (add "#[cfg(all(test, not(debug_assertions)))]" + "compile_error!(...)", or a "#![cfg(...)]" that requires debug_assertions): ${offenders.join(", ")}`
    );
  }

  // In-memory fixtures keep the guard check honest; they never weaken the real run above.
  const fakeRoot = path.join(root, "release-test-guard-fixture");
  const fakeIo = (files) => {
    const normalized = new Map(Object.entries(files).map(([file, text]) => [path.join(fakeRoot, file), text]));
    return {
      root: fakeRoot,
      read: (file) => {
        if (!normalized.has(file)) throw new Error(`fixture file missing: ${file}`);
        return normalized.get(file);
      },
      isFile: (file) => normalized.has(file),
      list: (folder) => {
        const names = new Set();
        for (const file of normalized.keys()) {
          if (file.startsWith(`${folder}${path.sep}`)) names.add(file.slice(folder.length + 1).split(path.sep)[0]);
        }
        return [...names];
      }
    };
  };
  const guard = "#[cfg(all(test, not(debug_assertions)))]\ncompile_error!(\"no release tests\");\nfn main() {}\n";
  const base = {
    "api/Cargo.toml": "[package]\nname = \"hangar-api\"\n",
    "api/src/lib.rs": "pub fn f() {}\n",
    "api/tests/own.rs": "#![cfg(all(windows, debug_assertions))]\n#[test]\nfn t() {}\n",
    "bridge/Cargo.toml": "[package]\nname = \"bridge\"\n\n[dependencies]\nhangar-api = { path = \"../api\", features = [\"x\"] }\n",
    "bridge/src/lib.rs": guard,
    "app/Cargo.toml": "[package]\nname = \"app\"\n\n[dependencies]\nbridge = { path = \"../bridge\" }\n\n[[bin]]\nname = \"helper\"\npath = \"src/helper.rs\"\ntest = false\n",
    // An inner attribute and a module holding a '{' char literal before the guard leave it
    // at the file's top level.
    "app/src/main.rs": `#![allow(dead_code)]\nmod m { fn x() -> char { '{' } }\n${guard}`,
    "app/src/helper.rs": "fn main() {}\n",
    "app/tests/flow.rs": "// a comment\n#![cfg(all(windows, any(debug_assertions, debug_assertions)))]\n",
    "devonly/Cargo.toml": "[package]\nname = \"devonly\"\n\n[dev-dependencies.hangar-api]\npath = \"../api\"\n",
    // Quotes in a comment, comment markers in strings and a quote char literal don't hide a
    // real guard.
    "devonly/src/lib.rs": `// don't "quote" this\nconst U: &str = "a//b /* c";\nconst R: &str = r#"x " // y"#;\nconst C: char = '"';\nfn l<'a>(s: &'a str) -> &'a str { s }\n${guard}`,
    "free/Cargo.toml": "[package]\nname = \"free\"\n\n[build-dependencies]\nhangar-api = { path = \"../api\" }\n",
    "free/src/lib.rs": "pub fn g() {}\n"
  };
  const members2 = ["api", "bridge", "app", "devonly", "free"].map((dir) => path.join(fakeRoot, dir));
  const clean = releaseTestGuardProblems(members2, fakeIo(base));
  if (clean.offenders.length !== 0 || clean.dependents.join(",") !== "hangar-api,bridge,app,devonly") {
    throw new Error(`The release-test guard check misread its clean fixture: ${JSON.stringify(clean)}`);
  }
  for (const [label, change, offender] of [
    ["a release-only test file", { "app/tests/flow.rs": "#![cfg(all(windows, not(debug_assertions)))]\n" }, "app/tests/flow.rs"],
    ["an any() that a release build can satisfy", { "app/tests/flow.rs": "#![cfg(any(debug_assertions, windows))]\n" }, "app/tests/flow.rs"],
    ["an unguarded src/bin target", { "app/src/bin/tool.rs": "fn main() {}\n" }, "app/src/bin/tool.rs"],
    ["an unguarded tests/<dir>/main.rs", { "app/tests/deep/main.rs": "#[test]\nfn t() {}\n" }, "app/tests/deep/main.rs"],
    ["an unguarded bench", { "bridge/benches/speed.rs": "fn main() {}\n" }, "bridge/benches/speed.rs"],
    ["an unguarded package reached through another", { "app/src/main.rs": "fn main() {}\n" }, "app/src/main.rs"],
    ["an unguarded dev-dependency user", { "devonly/src/lib.rs": "pub fn h() {}\n" }, "devonly/src/lib.rs"],
    ["an unguarded integration test of hangar-api", { "api/tests/own.rs": "#[test]\nfn t() {}\n" }, "api/tests/own.rs"],
    ["a guard that is only a line comment", { "bridge/src/lib.rs": "// #[cfg(all(test, not(debug_assertions)))] compile_error!(\"no release tests\");\npub fn f() {}\n" }, "bridge/src/lib.rs"],
    ["a guard inside a block comment", { "bridge/src/lib.rs": `/* outer /* nested */\n${guard}*/\npub fn f() {}\n` }, "bridge/src/lib.rs"],
    ["a guard inside a string", { "bridge/src/lib.rs": `const G: &str = "${guard.replace(/"/g, '\\"')}";\n` }, "bridge/src/lib.rs"],
    ["a guard inside a raw string", { "bridge/src/lib.rs": `const G: &str = r#"${guard}"#;\n` }, "bridge/src/lib.rs"],
    ["a guard only inside a module a feature leaves out", { "bridge/src/lib.rs": `#[cfg(feature = "x")]\nmod m {\n${guard}}\n` }, "bridge/src/lib.rs"],
    ["a guard under another outer attribute", { "bridge/src/lib.rs": `#[cfg(feature = "x")]\n${guard}` }, "bridge/src/lib.rs"]
  ]) {
    const problems = releaseTestGuardProblems(members2, fakeIo({ ...base, ...change }));
    if (!problems.offenders.includes(path.normalize(offender))) {
      throw new Error(`The release-test guard check accepted ${label} (fixture ${offender}).`);
    }
  }
}

// The application itself is offline, and the installer must be too. Tauri's default
// `downloadBootstrapper` attempts to fetch WebView2 during setup; on a clean,
// network-disabled Windows Sandbox it aborts before installing the Local edition.
// Both editions inherit this base bundle setting.
const tauriConfig = readJson(path.join(root, "apps/desktop/src-tauri/tauri.conf.json"));
const connectorTauriConfig = readJson(path.join(root, "apps/desktop/src-tauri/tauri.connector.conf.json"));
const localReleaseTauriConfig = readJson(path.join(root, "apps/desktop/src-tauri/tauri.release-local.conf.json"));
const connectorReleaseTauriConfig = readJson(path.join(root, "apps/desktop/src-tauri/tauri.release-connector.conf.json"));
function exactExternalBins(config, expected) {
  return JSON.stringify(config.bundle?.externalBin ?? []) === JSON.stringify(expected);
}
if (!exactExternalBins(tauriConfig, [])) {
  throw new Error("The base/Local Tauri configuration must not include Connector sidecars or CLI binaries.");
}
if (!exactExternalBins(connectorTauriConfig, ["binaries/code-hangar-mcp", "binaries/code-hangar"])) {
  throw new Error("The Connector Tauri configuration must include exactly the MCP sidecar and broker-only CLI.");
}
if (!exactExternalBins(localReleaseTauriConfig, ["binaries/code-hangar-elevated"])) {
  throw new Error("The Local release overlay must contain only the reviewed elevated helper.");
}
if (!exactExternalBins(connectorReleaseTauriConfig, [
  "binaries/code-hangar-elevated",
  "binaries/code-hangar-mcp",
  "binaries/code-hangar"
])) {
  throw new Error("The Connector release overlay must contain exactly the helper, MCP sidecar and broker-only CLI.");
}
const webviewInstallMode = tauriConfig.bundle?.windows?.webviewInstallMode;
if (
  webviewInstallMode?.type !== "offlineInstaller" ||
  Object.hasOwn(webviewInstallMode ?? {}, "silent")
) {
  throw new Error(
    "Both Windows installers must embed offline WebView2 without mode-specific fields that survive the canonical skip override."
  );
}
if (
  tauriConfig.bundle?.createUpdaterArtifacts !== undefined &&
  tauriConfig.bundle.createUpdaterArtifacts !== false
) {
  throw new Error("The base Tauri configuration may not create updater artifacts.");
}

// The tracked configuration deliberately remains `offlineInstaller`: a direct,
// non-canonical Tauri invocation must not silently omit the runtime. Canonical
// packaging alone generates a last-applied `skip` override and a pinned NSIS
// preinstall hook. The base object deliberately omits `silent`: Tauri deep-merges
// config objects, and retaining that offlineInstaller-only field would make the
// final `{ type: "skip" }` union invalid. The generated hook below still invokes
// the exact pinned runtime with `/silent /install`. Audit both the tracked hook
// and that generator here so an online/update path cannot be introduced between
// release preflights.
const webViewManifest = readJson(path.join(root, "scripts/release-inputs/webview2-x64.json"));
const expectedWebViewManifest = {
  schemaVersion: 1,
  filename: "MicrosoftEdgeWebView2RuntimeInstallerX64.exe",
  length: 258614480,
  sha256: "E7FA35755196AD9223596EF021A1CE6799509142EAA40BA35F634026BE50B831",
  fileVersion: "1.3.265.7",
  peMachine: "014C",
  signerSubject: "CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US",
  signerThumbprint: "4028CAD637509D4744B17EC5B42AED8D7A31E6AF",
  signerIssuer: "CN=Microsoft Code Signing PCA 2024, O=Microsoft Corporation, C=US",
  timestampThumbprint: "BBC9C5D5671DDBB03A4992BED5B9C82992CA33B8"
};
if (JSON.stringify(webViewManifest) !== JSON.stringify(expectedWebViewManifest)) {
  throw new Error("The tracked WebView2 release-input manifest drifted from the independently audited pin.");
}

const trackedNsisHookPath = path.join(
  root,
  "apps/desktop/src-tauri/windows/shell-integration.nsh"
);
const trackedNsisHook = fs.readFileSync(trackedNsisHookPath, "utf8");
const packagingCommonPath = path.join(root, "scripts/packaging-common.ps1");
const packagingCommon = fs.readFileSync(packagingCommonPath, "utf8");
const hookTemplateMatches = [
  ...packagingCommon.matchAll(/\$hookTemplate\s*=\s*@'([\s\S]*?)\r?\n'@/g)
];
if (hookTemplateMatches.length !== 1) {
  throw new Error("The canonical packaging script must contain exactly one generated NSIS hook template.");
}
const generatedNsisHookTemplate = hookTemplateMatches[0][1];
const forbiddenHookTokens = [
  /https?:\/\//i,
  /downloadBootstrapper/i,
  /EdgeUpdate/i,
  /Invoke-WebRequest/i,
  /Start-BitsTransfer/i,
  /\bcurl(?:\.exe)?\b/i,
  /\bwget(?:\.exe)?\b/i
];
for (const [label, hook] of [
  ["tracked NSIS hook", trackedNsisHook],
  ["generated pinned-WebView2 hook template", generatedNsisHookTemplate]
]) {
  const forbidden = forbiddenHookTokens.find((pattern) => pattern.test(hook));
  if (forbidden) {
    throw new Error(`${label} contains a forbidden outbound/download token: ${forbidden}`);
  }
}
if (
  !/!ifndef\s+CODEHANGAR_PINNED_WEBVIEW2_READY[\s\S]*?!error/i.test(trackedNsisHook) ||
  (trackedNsisHook.match(/!macro\s+NSIS_HOOK_PREINSTALL\b/g) ?? []).length !== 1 ||
  !/!macro\s+NSIS_HOOK_PREINSTALL\b\s*!insertmacro\s+CODEHANGAR_INSTALL_PINNED_WEBVIEW2/i.test(
    trackedNsisHook
  )
) {
  throw new Error("The tracked NSIS hook no longer fails closed or installs pinned WebView2 first.");
}
for (const marker of [
  "!define CODEHANGAR_PINNED_WEBVIEW2_READY 1",
  "File /oname=$PLUGINSDIR\\__FILENAME__",
  "SetEnvironmentVariableW(w \"CODEHANGAR_PINNED_WEBVIEW2_PATH\"",
  "[Environment]::GetEnvironmentVariable('CODEHANGAR_PINNED_WEBVIEW2_PATH','Process')",
  "[System.IO.File]::OpenRead",
  "[System.Security.Cryptography.SHA256]::Create",
  "[Console]::Out.Write($$actual)",
  "__SHA256__",
  "DetailPrint \"Pinned WebView2 extracted SHA256 verified: $1\"",
  "Microsoft\\EdgeWebView\\Application",
  "ExecWait",
  "/silent /install",
  "0x80040828",
  "Abort"
]) {
  if (!generatedNsisHookTemplate.includes(marker)) {
    throw new Error(`The generated pinned-WebView2 hook is missing security marker: ${marker}`);
  }
}
if (/Get-FileHash|Import-Module|PSModulePath|\/reboot/i.test(generatedNsisHookTemplate)) {
  throw new Error("The generated WebView2 hook may not use module-resolved hashing or automatic reboot flags.");
}
for (const marker of [
  "createUpdaterArtifacts = $false",
  "minimumWebview2Version = $null",
  'webviewInstallMode = [ordered]@{ type = "skip" }',
  "nsis = [ordered]@{ installerHooks = $hookPath }"
]) {
  if (!packagingCommon.includes(marker)) {
    throw new Error(`The canonical last-applied Tauri override is missing: ${marker}`);
  }
}

// CI's workspace lanes must leave the Connector surface out. Its runtime crates
// link hangar-api with agent_automation, while the broker-only CLI is a shipped
// Connector artifact that must never be mistaken for a core/Local build output.
// They get their own lane instead (mirrors scripts/local-ci.ps1).
const connectedAppCrates = ["hangar-mcp", "code-hangar-mcp", "hangar-appconfig", "code-hangar-cli"];
const connectedRuntimeCrates = ["hangar-mcp", "code-hangar-mcp", "hangar-appconfig"];
function ciWorkflowLaneProblems(workflow) {
  const problems = [];
  const cargoRuns = workflow
    .split(/\r?\n/)
    .map((line) => /^\s*-\s*run:\s*(cargo\s+(?:test|clippy)\b.*)$/.exec(line)?.[1])
    .filter(Boolean);
  for (const run of cargoRuns.filter((command) => /\s--workspace\b/.test(command))) {
    const missing = connectedAppCrates.filter(
      (name) => !new RegExp(`\\s--exclude\\s+${name}(?:\\s|$)`).test(run)
    );
    if (missing.length > 0) problems.push(`'${run}' does not exclude ${missing.join(", ")}`);
  }
  for (const verb of ["test", "clippy"]) {
    const runtimeLane = cargoRuns.some(
      (command) =>
        new RegExp(`^cargo\\s+${verb}\\b`).test(command)
        && connectedRuntimeCrates.every((name) => new RegExp(`\\s-p\\s+${name}(?:\\s|$)`).test(command))
        && !/\s-p\s+code-hangar-cli(?:\s|$)/.test(command)
    );
    if (!runtimeLane) problems.push(`no separate 'cargo ${verb}' lane for ${connectedRuntimeCrates.join(", ")}`);
    const cliLane = cargoRuns.some(
      (command) =>
        new RegExp(`^cargo\\s+${verb}\\b`).test(command)
        && /\s-p\s+code-hangar-cli(?:\s|$)/.test(command)
        && connectedRuntimeCrates.every((name) => !new RegExp(`\\s-p\\s+${name}(?:\\s|$)`).test(command))
    );
    if (!cliLane) problems.push(`no isolated 'cargo ${verb}' lane for code-hangar-cli`);
  }
  return problems;
}
if (
  ciWorkflowLaneProblems("      - run: cargo test --workspace --no-default-features --features core\n").length === 0
  || ciWorkflowLaneProblems(
    [
      "      - run: cargo test --workspace --exclude hangar-mcp --exclude code-hangar-mcp --exclude hangar-appconfig --exclude code-hangar-cli --no-default-features --features core",
      "      - run: cargo test -p hangar-mcp -p code-hangar-mcp -p hangar-appconfig -p code-hangar-cli",
      "      - run: cargo clippy -p hangar-mcp -p code-hangar-mcp -p hangar-appconfig -p code-hangar-cli --all-targets -- -D warnings"
    ].join("\n")
  ).length === 0
  || ciWorkflowLaneProblems(
    [
      "      - run: cargo test --workspace --exclude hangar-mcp --exclude code-hangar-mcp --exclude hangar-appconfig --exclude code-hangar-cli --no-default-features --features core",
      "      - run: cargo test -p hangar-mcp -p code-hangar-mcp -p hangar-appconfig",
      "      - run: cargo clippy -p hangar-mcp -p code-hangar-mcp -p hangar-appconfig --all-targets -- -D warnings",
      "      - run: cargo test -p code-hangar-cli",
      "      - run: cargo clippy -p code-hangar-cli --all-targets -- -D warnings"
    ].join("\n")
  ).length !== 0
) {
  throw new Error("The CI workspace-lane rule doesn't catch what it must.");
}
const ciWorkflowPath = path.join(root, ".github/workflows/ci.yml");
if (fs.existsSync(ciWorkflowPath)) {
  const workflow = fs.readFileSync(ciWorkflowPath, "utf8");
  const problems = ciWorkflowLaneProblems(workflow);
  if (problems.length > 0) {
    throw new Error(`.github/workflows/ci.yml lets feature unification enable agent_automation in a workspace lane:\n${problems.join("\n")}`);
  }

  // These exact workspace commands prove the complete Local and Connector
  // runtime graphs, including the feature-gated hangar-agent and hangar-db
  // tests, while keeping every connected-app crate and the CLI outside those
  // graphs. The release checks also prove that the debug-only synthetic CLI
  // hooks are inert with all CLI features and in the authoritative wrapper's
  // release build.
  const releaseSurfaceMarkers = [
    "cargo test --locked --offline --workspace --exclude hangar-mcp --exclude code-hangar-mcp --exclude hangar-appconfig --exclude code-hangar-cli --no-default-features --features mutation",
    "cargo clippy --locked --offline --workspace --exclude hangar-mcp --exclude code-hangar-mcp --exclude hangar-appconfig --exclude code-hangar-cli --all-targets --no-default-features --features mutation -- -D warnings",
    "cargo test --locked --offline --workspace --exclude hangar-mcp --exclude code-hangar-mcp --exclude hangar-appconfig --exclude code-hangar-cli --no-default-features --features agent_automation",
    "cargo clippy --locked --offline --workspace --exclude hangar-mcp --exclude code-hangar-mcp --exclude hangar-appconfig --exclude code-hangar-cli --all-targets --no-default-features --features agent_automation -- -D warnings",
    "cargo check --locked --offline -p code-hangar-cli --all-features --release",
    "cargo check --locked --offline -p hangar-api --release --features synthetic_cli_e2e --bin code-hangar-synthetic-e2e-child",
    "cargo test --locked --offline -p hangar-api --features synthetic_cli_e2e --test cli_synthetic_e2e",
    "cargo build --locked --offline -p code-hangar-cli -p code-hangar-mcp --release",
    "$targetTriple = ([string]$hostLine).Substring('host: '.Length).Trim()",
    "Copy-Item -LiteralPath 'target/release/code-hangar.exe'",
    "Destination (Join-Path $binaryRoot \"code-hangar-$targetTriple.exe\")",
    "Copy-Item -LiteralPath 'target/release/code-hangar-mcp.exe'",
    "Destination (Join-Path $binaryRoot \"code-hangar-mcp-$targetTriple.exe\")",
    "npm --workspace apps/desktop run build:connector",
    "npx tauri build --no-bundle --features agent_automation --config src-tauri/tauri.connector.conf.json -- --locked --offline",
    "npm --workspace apps/desktop run build:local",
    "npx tauri build --no-bundle --features mutation -- --locked --offline"
  ];
  const missingReleaseSurfaceMarkers = releaseSurfaceMarkers.filter((marker) => !workflow.includes(marker));
  if (missingReleaseSurfaceMarkers.length > 0) {
    throw new Error(
      `.github/workflows/ci.yml does not prove the exact Local/Connector CLI surface:\n${missingReleaseSurfaceMarkers.join("\n")}`
    );
  }
  for (const marker of releaseSurfaceMarkers) {
    const mutated = workflow.replace(marker, "<removed-release-surface-marker>");
    const mutationMisses = releaseSurfaceMarkers.filter((candidate) => !mutated.includes(candidate));
    if (mutated === workflow || !mutationMisses.includes(marker)) {
      throw new Error(`The exact CI release-surface guard did not reject removal of: ${marker}`);
    }
  }
}
const localCi = fs.readFileSync(path.join(root, "scripts/local-ci.ps1"), "utf8");
const localCiExcludeBlock = /\$connectedAppCrates\s*=\s*@\(([\s\S]*?)\r?\n\)/.exec(localCi)?.[1] ?? "";
if (!/"--exclude"\s*,\s*"code-hangar-cli"/.test(localCiExcludeBlock)) {
  throw new Error("scripts/local-ci.ps1 must exclude code-hangar-cli from every workspace feature lane.");
}
for (const marker of [
  /cargo test Connector CLI[^\n]*-p code-hangar-cli/,
  /cargo clippy Connector CLI[^\n]*-p code-hangar-cli/,
  /cargo build Connector CLI release[^\n]*-p code-hangar-cli[^\n]*--release/
]) {
  if (!marker.test(localCi)) {
    throw new Error(`scripts/local-ci.ps1 is missing its Connector CLI lane marker: ${marker}`);
  }
}

// The connected-AI / connector surface. Must never appear in an offline (non-AI) edition.
const aiAndConnectorPackages = [
  "hangar-agent",
  // Connected-AI-app surface — feature-gated and never in an offline edition.
  // Named explicitly so the guard enforces what SECURITY_INVARIANTS.md promises,
  // rather than relying on transitive coverage from the hangar-agent denial.
  "hangar-appconfig",
  "hangar-mcp",
  "code-hangar-mcp",
  "code-hangar-cli",
  // AI outbound-network crate — must never be in an offline edition's graph.
  "hangar-ai"
];

// The Rust dependency tree of one build, as `cargo tree` resolves it. Cargo missing is a failure,
// never a skip: a check that cannot run must not print success. Pass --static-only to skip the
// tree checks on purpose.
function cargoTreePackages(treeArguments, label, command = "cargo") {
  const cargoTree = spawnSync(
    command,
    ["tree", "--locked", "--offline", ...treeArguments, "--prefix", "none"],
    { cwd: root, encoding: "utf8", windowsHide: true }
  );
  if (cargoTree.error?.code === "ENOENT") {
    throw new Error(
      `'${command}' was not found, so the '${label}' dependency tree was not checked. Install the Rust toolchain, or run with --static-only to skip the tree checks on purpose.`
    );
  }
  if (cargoTree.error) throw cargoTree.error;
  if (cargoTree.status !== 0) {
    throw new Error(`cargo tree failed while checking the '${label}' dependencies:\n${cargoTree.stderr}`);
  }
  // package name -> the versions of it in the tree
  const packages = new Map();
  for (const line of cargoTree.stdout.split(/\r?\n/)) {
    const match = /^([A-Za-z0-9_.-]+)\s+v(\S+)/.exec(line.trim());
    if (!match) continue;
    if (!packages.has(match[1])) packages.set(match[1], new Set());
    packages.get(match[1]).add(match[2]);
  }
  return packages;
}

// Guard the rule itself: a missing cargo must throw, not warn and pass.
{
  let threw = false;
  try {
    cargoTreePackages(["-p", "code-hangar-desktop"], "self-test", "codehangar-no-such-cargo-binary");
  } catch {
    threw = true;
  }
  if (!threw) throw new Error("A missing cargo must fail the dependency tree check, not skip it.");
}

// Assert a build's dependency tree contains no denied outbound-network crate (except
// `allowedNetworkDeps`) and none of `forbiddenPackages`. SQLCipher at-rest crypto is allowed only
// transitively via rusqlite.
function checkEditionTree(label, treeArguments, forbiddenPackages, allowedNetworkDeps = []) {
  const activeRustPackages = cargoTreePackages(treeArguments, label);
  const bad = [...deniedManifestDeps].filter(
    (dep) => activeRustPackages.has(dep) && !allowedNetworkDeps.includes(dep)
  );
  if (bad.length > 0) {
    throw new Error(`The '${label}' dependency tree contains denied outbound/network crates: ${bad.join(", ")}`);
  }
  const forbidden = forbiddenPackages.filter((dep) => activeRustPackages.has(dep));
  if (forbidden.length > 0) {
    throw new Error(`The '${label}' dependency tree contains forbidden feature-gated packages: ${forbidden.join(", ")}`);
  }
  const activeSqlCipherCrypto = [...sqlCipherAtRestCryptoDeps].filter((dep) => activeRustPackages.has(dep));
  if (activeSqlCipherCrypto.length > 0 && !(activeRustPackages.has("rusqlite") && activeRustPackages.has("libsqlite3-sys"))) {
    throw new Error(`SQLCipher at-rest crypto crates are present without rusqlite/libsqlite3-sys: ${activeSqlCipherCrypto.join(", ")}`);
  }
  if (activeSqlCipherCrypto.length > 0) {
    console.log(`['${label}'] Allowed SQLCipher at-rest crypto dependencies: ${activeSqlCipherCrypto.join(", ")}.`);
  }
  return activeRustPackages;
}

// The Connector's HTTP client must reach the build only through hangar-ai: every package that
// depends directly on reqwest must be hangar-ai.
function checkNetworkClientOnlyViaAiCrate(label, treeArguments, activeRustPackages) {
  const others = [];
  for (const version of activeRustPackages.get("reqwest") ?? []) {
    const dependents = cargoTreePackages(
      ["-i", `reqwest@${version}`, "--depth", "1", ...treeArguments],
      `${label}, reqwest ${version} dependents`
    );
    others.push(...[...dependents.keys()].filter((name) => name !== "reqwest" && name !== "hangar-ai"));
  }
  if (others.length > 0) {
    throw new Error(`In the '${label}' build, reqwest is linked by more than hangar-ai: ${others.join(", ")}`);
  }
}

// Stronger stdio-connector regression: resolve its exact locked tree offline and reject the
// online AI crate plus every known HTTP/DNS/TLS transport package. This intentionally uses the
// same `cargo tree --locked --offline -p code-hangar-mcp` command a reviewer can rerun directly.
function checkMcpStdioTree() {
  const label = "Connector MCP sidecar as packaged (local stdio only)";
  const treeArguments = ["-p", "code-hangar-mcp"];
  const active = checkEditionTree(label, treeArguments, ["hangar-ai"]);
  const outbound = [...outboundTransportTreeDeps].filter((dep) => active.has(dep));
  if (outbound.length > 0) {
    throw new Error(
      `The '${label}' dependency tree contains outbound transport/TLS packages: ${outbound.join(", ")}`
    );
  }
  if (!active.has("hangar-credentials")) {
    throw new Error(
      `The '${label}' tree lost the local credential boundary (hangar-credentials: token wiping and the fake-vault guard).`
    );
  }
}

// The command-line client is a thin Connector-only broker peer. It must never
// become a second authorization/database implementation or acquire a network
// transport through transitive dependency drift.
function checkCliTree() {
  const label = "Connector CLI (local named-pipe broker only)";
  const active = checkEditionTree(
    label,
    ["-p", "code-hangar-cli", "--edges", "normal"],
    [...cliForbiddenAuthorityDeps]
  );
  for (const required of ["hangar-agent", "hangar-credentials"]) {
    if (!active.has(required)) {
      throw new Error(`The '${label}' tree lost required local boundary package: ${required}`);
    }
  }
  const outbound = [...outboundTransportTreeDeps, "socket2", "mio", "tokio"]
    .filter((dependency) => active.has(dependency));
  if (outbound.length > 0) {
    throw new Error(
      `The '${label}' dependency tree contains outbound/asynchronous transport packages: ${outbound.join(", ")}`
    );
  }
}

const desktop = ["-p", "code-hangar-desktop"];
// Network crates hangar-ai's client brings in. Everything else in the deny list stays denied.
const connectorNetworkDeps = ["reqwest", "hyper", "native-tls"];

if (!staticOnly) {
  // `core`: the strictest proof — read-only, no mutation either.
  checkEditionTree("core", [...desktop, "--no-default-features", "--features", "core"], ["hangar-mutation", ...aiAndConnectorPackages]);
  // `mutation`: the shipped LOCAL edition. It CAN delete (hangar-mutation is allowed) but must stay
  // 100% local — no AI, no connector, and no outbound-network crate.
  checkEditionTree("mutation", [...desktop, "--no-default-features", "--features", "mutation"], ["hangar-intelligence", ...aiAndConnectorPackages]);
  checkEditionTree("core,local_intelligence", [...desktop, "--no-default-features", "--features", "core,local_intelligence"], ["hangar-mutation", ...aiAndConnectorPackages]);
  checkEditionTree("mutation,local_intelligence", [...desktop, "--no-default-features", "--features", "mutation,local_intelligence"], aiAndConnectorPackages);
  checkEditionTree("local model", ["-p", "code-hangar-local-model", "--no-default-features"], aiAndConnectorPackages);

  // The exact feature sets that ship, with default features left on as the build commands
  // leave them (scripts/packaging-common.ps1: `cargo build -p code-hangar-desktop --features
  // <mutation|agent_automation>`, the helper/verifier and the MCP sidecar).
  checkEditionTree("default build", desktop, ["hangar-mutation", ...aiAndConnectorPackages]);
  checkEditionTree("Local as packaged", [...desktop, "--features", "mutation"], ["hangar-intelligence", ...aiAndConnectorPackages]);
  checkEditionTree("elevated helper as packaged", ["-p", "hangar-mutation", "--features", "mutation"], ["hangar-intelligence", ...aiAndConnectorPackages]);
  const connectorArguments = [...desktop, "--features", "agent_automation"];
  const connector = checkEditionTree(
    "Connector as packaged",
    connectorArguments,
    [],
    connectorNetworkDeps
  );
  checkNetworkClientOnlyViaAiCrate("Connector as packaged", connectorArguments, connector);
  checkMcpStdioTree();
  checkCliTree();
  // Dev-dependencies belong to test executables. The credential-isolation
  // fixture must never initialise the in-memory vault in a shipped binary.
  for (const args of [connectorArguments, ["-p", "code-hangar-mcp"], ["-p", "code-hangar-cli"]]) {
    const packages = cargoTreePackages([...args, "--edges", "normal"], "packaged credential storage");
    if (packages.has("hangar-test-fixtures")) {
      throw new Error(`The packaged credential path links test fixtures: ${args.join(" ")}`);
    }
    // The in-memory test vault is a feature of hangar-credentials itself; only the test
    // fixture turns it on. A packaged build with it on would keep keys in memory only.
    const features = spawnSync(
      "cargo",
      ["tree", "--locked", "--offline", ...args, "--edges", "normal,features", "--invert", "hangar-credentials", "--prefix", "none"],
      { cwd: root, encoding: "utf8", windowsHide: true }
    );
    if (features.error) throw features.error;
    if (features.status !== 0) {
      throw new Error(`cargo tree failed while checking hangar-credentials features:\n${features.stderr}`);
    }
    if (/hangar-credentials feature "test-process"/.test(features.stdout)) {
      throw new Error(`A packaged build turns on the test vault (hangar-credentials "test-process"): ${args.join(" ")}`);
    }
  }
}

console.log(
  `No denied outbound-network ${staticOnly ? "manifest/static packaging" : "dependency"} paths found; canonical Windows packaging pins and preinstalls offline WebView2 without updater/download paths.`
);
