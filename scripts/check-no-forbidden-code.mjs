import fs from "node:fs";
import path from "node:path";

const root = process.cwd();
const scanRoots = ["apps", "crates", "scripts"];

const deniedPatterns = [
  { pattern: /\bfetch\s*\(/, message: "browser fetch call" },
  { pattern: /\bWebSocket\s*\(/, message: "WebSocket client" },
  { pattern: /\bEventSource\s*\(/, message: "EventSource client" },
  { pattern: /\bTcpStream\b|\bUdpSocket\b/, message: "raw network socket" },
  { pattern: /\bplan_execute\b|\bbackup_run\b|\bquarantine_|\bpermanent_delete\b/, message: "mutation or execution command" },
  { pattern: /\btrusted_agent_|\bagent_(?:project_context|plan_|read_|activity_|scope|register|revoke|server)|\bmcp\b/i, message: "agent IPC/MCP surface" },
  { pattern: /\bgit\s+(fetch|pull|push|clone)\b/i, message: "remote Git operation" },
  { pattern: /\btauri_plugin_updater\b|\bplugin-updater\b/i, message: "auto-updater" },
  { pattern: /\btelemetry\b|\banalytics\b|\bsentry\b/i, message: "telemetry or analytics" }
];

const allowedFiles = new Set([
  path.normalize("scripts/check-no-outbound-deps.mjs"),
  path.normalize("scripts/check-no-forbidden-code.mjs"),
  path.normalize("scripts/check-direct-outbound.mjs")
]);

// Mutation/execution identifiers (quarantine_, backup_run, permanent_delete,
// plan_execute) are permitted only inside the dedicated, feature-gated mutation
// crate. They remain forbidden in every other crate/app so no executor can leak
// into the strict core lane.
const mutationCrateDir = path.normalize("crates/hangar-mutation");
const mutationApiFile = path.normalize("crates/hangar-api/src/lib.rs");

// Phase 5/6 agent + connected-AI-app surfaces are permitted only inside these
// dedicated, feature-gated crates/binaries, which the strict core lane and Local
// edition never link.
// The exception is deliberately narrow: it lifts ONLY the agent/IPC/connected-
// app naming ban. Outbound sockets, fetch/WebSocket clients, telemetry and the
// mutation/execution identifiers remain forbidden even here.
const agentSurfaceDirs = [
  "crates/hangar-agent", // Phase 5 local named-pipe automation
  "crates/hangar-mcp", // connected-AI-app JSON-RPC stdio runtime
  "crates/hangar-appconfig", // safe per-host config writer (registers the server)
  "apps/mcp-server", // the standalone connected-AI-app server binary
  // Thin Connector-only named-pipe client. Dependency guards separately pin it
  // away from hangar-api, the database, mutation, AI and MCP crates.
  "apps/cli"
].map((dir) => path.normalize(dir));
const agentSurfaceFiles = [
  // Connector-edition Tauri override: names the code-hangar-mcp sidecar. Used ONLY
  // by the connector build (`tauri build --config ...`); Local/core builds read only
  // tauri.conf.json, so this MCP reference never reaches the Local edition.
  "apps/desktop/src-tauri/tauri.connector.conf.json",
  // Release-only Connector overlay. The packaging contract hashes it and only
  // package-connector.ps1 passes it; the Local release overlay is a distinct file.
  "apps/desktop/src-tauri/tauri.release-connector.conf.json",
  // Offline packaging validator names the Connector MCP sidecar solely to prove
  // its edition/config boundary; it is not linked into either shipped binary.
  "scripts/packaging-preflight.mjs"
].map((file) => path.normalize(file));

// Read-only file-name knowledge base: it NAMES the steering files AI tools generate
// (incl. `.mcp.json`) to describe them in the UI. It ships in every edition and contains
// no MCP/agent code — only string literals naming files it may find on disk. This lifts
// ONLY the agent/IPC/MCP NAMING ban for these two files; fetch/socket/mutation/telemetry
// patterns are still enforced on them.
const aiToolKnowledgeFiles = [
  "apps/desktop/src/ai-tool-files.ts",
  "apps/desktop/src/__tests__/ai-tool-files.test.ts",
  // Contract test that reads SECURITY_INVARIANTS.md and asserts the MCP cleanup
  // boundary as inert documentation text. It contains no production surface.
  "apps/desktop/src/__tests__/security-docs-delete-contract.test.ts"
].map((file) => path.normalize(file));

// DEV-only browser rehearsal fixture for the Connected AI apps panel. It is reached solely
// through the dynamic import in apps/desktop/src/connectorApi.ts, which is guarded by
// `import.meta.env.DEV` plus a browser-only scenario, so no production bundle of EITHER
// edition contains it; scripts/check-frontend-edition.mjs asserts that its
// `CodeHangar-QA-VIRTUAL` / `QA-NOT-A-REAL-ENDPOINT` markers are absent from both bundles.
// The fixture only NAMES a host's `mcp.json` config path as inert string data. This lifts
// ONLY the agent/IPC/MCP NAMING ban for that file; fetch/socket/mutation/telemetry patterns
// are still enforced on it.
const connectorRehearsalFixtureFiles = [
  "apps/desktop/src/connectorFixtures.ts"
].map((file) => path.normalize(file));

// The protected-zone classifier recognizes sensitive AI-tool configuration
// filenames and secret-variable markers so they can be excluded from preview,
// indexing and disclosure. It contains no IPC implementation. Lift only the
// agent/MCP naming rule for this exact reviewed file; every other denied rule
// remains active.
const protectedMarkerKnowledgeFiles = [
  "crates/hangar-protect/src/lib.rs"
].map((file) => path.normalize(file));

// Review & clean's delete commands (Back up then delete, the Recycle Bin and
// Delete permanently with no backup) are for the person in the app only. Their
// names and the module that serves them must never appear anywhere in the
// connected-app crates or binary, comments included, so no tool, request or
// approval can be wired to them.
const connectorDeleteDirs = [
  "crates/hangar-mcp",
  "crates/hangar-appconfig",
  "apps/mcp-server",
  "apps/cli"
].map((dir) => path.normalize(dir));
const connectorDeletePattern = /mutation_delete_|mutation_recycle_|delete_flow/;

// The Connector CLI is intentionally a thin, typed client. Keep its complete
// broker method vocabulary positive and closed: adding a new AgentMethod to the
// shared protocol must never make it reachable from the CLI by accident. In
// particular, only CleanupRequestReview may file a cleanup request. The legacy
// cleanup Request* wire names are server-retired and have no CLI or MCP mapping;
// delete/approval/execution methods have no CLI representation at all.
const cliDir = path.normalize("apps/cli");
const cliAllowedAgentMethods = new Set([
  "Status",
  "WhoAmI",
  "Capabilities",
  "ListCatalog",
  "AgentProjectContext",
  "ListContextFiles",
  "ListProjectNav",
  "ExplainFolder",
  "AgentReadBody",
  "DeepHistorySearch",
  "GetProjectGraph",
  "NodeRelationships",
  "ListOrphanAssets",
  "NodeOrphanStatus",
  "ListDuplicateCandidates",
  "ConfirmDuplicateGroup",
  "ProjectGitStatus",
  "ListAdapters",
  "CommentsList",
  "CommentsAdd",
  "CommentsEdit",
  "ListMyRequests",
  "CleanupInspect",
  "CleanupRequestReview",
  "CliRevocationVerify",
  // AI total control v2 (owner decision of 12 Oct 2026, SECURITY_INVARIANTS.md): the CLI
  // may FILE these requests and read their settings. The person confirms each one in
  // Windows or the request list, and only the desktop carries it out; the CLI still has
  // no approve, resolve, execute or delete command of its own.
  "AiRequestSettings",
  "RequestAddFolder",
  "RequestBackupFiles",
  "RequestMoveToRecovery",
  "RequestDeleteFiles",
  "RequestSettingChange",
  // AI tools as clients (owner decision of 13 Oct 2026, docs/ai-as-a-client-v3.md):
  // one action from Code Hangar's closed action table, checked by the desktop
  // against the table, the action's typed arguments and the profile's projects.
  // The table itself keeps the tool's own permissions and request answers out.
  "AppAction",
  "ListAppActions"
]);
const cliMutationSymbolPattern = /\b(?:AgentPlanExecute|PlanExecute|ExecutePlan|ApproveRequest|RequestApprove|ResolveRequest|RequestResolve|RequestPermanentDelete|RequestReadBody|RequestBackupProtected|RequestMoveToHolding|RequestCommentChange|RequestKeySave|Mutation[A-Za-z0-9_]*(?:Execute|Delete|Recycle|Restore|Recovery)[A-Za-z0-9_]*|(?:Delete|Recycle|Restore|Recovery)[A-Z][A-Za-z0-9_]*|agent_plan_execute|plan_execute|execute_plan|approve_request|request_approve|resolve_request|request_resolve|mutation_[a-z0-9_]*(?:execute|delete|recycle|restore|recovery)[a-z0-9_]*|(?:delete|recycle|restore|recovery)_[a-z0-9_]+)\b/;
const cliGenericMethodPattern = /\b(?:serde_json::from_(?:str|slice|value)|AgentMethod::deserialize|parse)\b[^\n;]{0,160}\bAgentMethod\b/;
const cliDangerousCommandPattern = /["'](?:approve|resolve|execute|delete|recycle|restore|recovery)["']\s*=>/i;
const requiredCliForbiddenFlags = [
  "--yes",
  "--force",
  "--method",
  "--token",
  "--access-token",
  "--credential",
  "--params",
  "--json-params",
  "--plan",
  "--plan-json",
  "--destination",
  "--confirmation-token"
];

function cliAuthoritySymbolViolation(rel, text) {
  if (!(rel === cliDir || rel.startsWith(`${cliDir}${path.sep}`))) return null;
  // AgentMethod and executable command symbols live only in the Rust client.
  // Feeding Cargo TOML through a source-language lexer made an apostrophe in a
  // comment look like an unclosed character literal and failed the guard for a
  // non-code file before it could inspect the actual CLI implementation.
  if (!rel.endsWith(".rs")) return null;
  let code;
  try { code = lexicalMask(text, true, true); }
  catch { return "unparseable CLI source"; }
  for (const match of code.matchAll(/\b(?:hangar_agent::)?AgentMethod::([A-Za-z][A-Za-z0-9_]*)\b/g)) {
    if (!cliAllowedAgentMethods.has(match[1])) return `AgentMethod::${match[1]}`;
  }
  const mutation = code.match(cliMutationSymbolPattern);
  if (mutation) return mutation[0];
  const generic = code.match(cliGenericMethodPattern);
  if (generic) return generic[0];
  const dangerousCommand = stripComments(text, rel.endsWith(".rs")).match(cliDangerousCommandPattern);
  return dangerousCommand ? dangerousCommand[0] : null;
}

function cliForbiddenFlagContractViolation(text) {
  const declaration = text.match(/const\s+FORBIDDEN_FLAGS\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/);
  if (!declaration) return "missing FORBIDDEN_FLAGS declaration";
  const present = new Set(
    [...declaration[1].matchAll(/["']([^"']+)["']/g)].map((match) => match[1])
  );
  const missing = requiredCliForbiddenFlags.find((flag) => !present.has(flag));
  if (missing) return `missing forbidden flag ${missing}`;
  if (!/reject_forbidden_arguments\s*\(\s*&args\s*\)\s*\?\s*;/.test(text)) {
    return "parsed arguments do not pass through reject_forbidden_arguments";
  }
  return null;
}

function connectorDeleteViolation(rel, text) {
  if (!connectorDeleteDirs.some((dir) => rel === dir || rel.startsWith(`${dir}${path.sep}`))) return null;
  const match = text.match(connectorDeletePattern);
  return match ? match[0] : null;
}

// Guard the rule itself: a planted command name in the connector crate must
// fail, and the same name in the app's own API crate must not.
if (
  connectorDeleteViolation(path.normalize("crates/hangar-mcp/src/lib.rs"), 'call("mutation_delete_start")') === null
  || connectorDeleteViolation(path.normalize("apps/mcp-server/src/main.rs"), "hangar_api::mutation_recycle_status") === null
  || connectorDeleteViolation(path.normalize("apps/cli/src/main.rs"), "delete_flow::start()") === null
  || connectorDeleteViolation(path.normalize("crates/hangar-appconfig/src/lib.rs"), "// see delete_flow") === null
  || connectorDeleteViolation(path.normalize("crates/hangar-api/src/lib.rs"), "mod delete_flow; mutation_delete_start") !== null
) {
  throw new Error("The connected-app delete-command rule doesn't catch what it must.");
}

// Mutation tests for the CLI authority guard. Each planted escape must fail;
// the two permitted cleanup methods and a normal read must remain accepted.
const cliGuardFixture = path.normalize("apps/cli/src/args.rs");
for (const safe of [
  "AgentMethod::CleanupInspect",
  "AgentMethod::CleanupRequestReview",
  "AgentMethod::AgentReadBody",
  "AgentMethod::CliRevocationVerify",
  "AgentMethod::RequestDeleteFiles",
  "AgentMethod::AppAction",
  "AgentMethod::ListAppActions",
  'match verb { "delete-files" => file(), _ => {} }'
]) {
  const violation = cliAuthoritySymbolViolation(cliGuardFixture, safe);
  if (violation !== null) {
    throw new Error(`The CLI authority allowlist rejects permitted method ${safe}: ${violation}`);
  }
}
if (cliAuthoritySymbolViolation(path.normalize("apps/cli/Cargo.toml"), "# pair's identifier") !== null) {
  throw new Error("The CLI authority guard is parsing non-Rust package metadata as executable source.");
}
for (const planted of [
  "AgentMethod::RequestPermanentDelete",
  "AgentMethod::RequestReadBody",
  "fn x() { mutation_delete_start(); }",
  "fn x() { let _ = ExecutePlan::new(); }",
  'match command { "approve" => run(), _ => {} }',
  'match verb { "delete" => run(), _ => {} }',
  "AgentMethod::RequestPermanentDelete",
  "AgentMethod::AgentPlanExecute",
  "AgentMethod::AgentRequestResolve",
  "let method = serde_json::from_str::<AgentMethod>(raw)?;"
]) {
  if (cliAuthoritySymbolViolation(cliGuardFixture, planted) === null) {
    throw new Error(`The CLI authority allowlist misses planted escape: ${planted}`);
  }
}

const cliFlagsFixture = `
const FORBIDDEN_FLAGS: &[&str] = &[${requiredCliForbiddenFlags.map((flag) => `"${flag}"`).join(",")}];
fn parse(args: Vec<String>) -> Result<(), Error> { reject_forbidden_arguments(&args)?; Ok(()) }
`;
if (
  cliForbiddenFlagContractViolation(cliFlagsFixture) !== null
  || cliForbiddenFlagContractViolation(cliFlagsFixture.replace('"--force",', "")) === null
  || cliForbiddenFlagContractViolation(cliFlagsFixture.replace("reject_forbidden_arguments(&args)?;", "")) === null
) {
  throw new Error("The CLI dangerous-flag contract doesn't fail closed under mutation.");
}

// New AI cleanup filings have one authority path: CleanupInspect followed by a
// consumed one-use capability in CleanupRequestReview. Protocol-v2 keeps three
// legacy enum names solely to return an explicit migration refusal. Pin both
// enforcement layers: the dispatcher must refuse before method-specific work,
// and the generic authenticated request writer must not allow those row kinds.
const retiredCleanupMethodNames = [
  "RequestBackupProtected",
  "RequestMoveToHolding",
  "RequestPermanentDelete"
];
const retiredCleanupKinds = ["backup_protected", "move_to_holding", "final_remove"];

function retiredCleanupFilingViolation(apiText, dbText) {
  const runBody = rustFunctionBody(apiText, "fn run_automation_method(");
  if (!runBody) return "missing run_automation_method dispatcher";
  let apiCode;
  try { apiCode = lexicalMask(runBody, true, true); }
  catch { return "unparseable hangar-api source"; }
  if (!/if\s+automation_method_is_retired_cleanup_filing\s*\(\s*&method\s*\)\s*\{\s*return\s+Err\s*\(\s*RETIRED_CLEANUP_REQUEST_REFUSAL\.to_string\s*\(\s*\)\s*\)\s*;/s.test(apiCode)) {
    return "missing fixed pre-dispatch legacy-cleanup refusal";
  }
  for (const method of retiredCleanupMethodNames) {
    const individualArm = new RegExp(`^\\s*hangar_agent::AgentMethod::${method}\\s*=>`, "m");
    if (individualArm.test(apiCode)) return `direct dispatcher arm for ${method}`;
  }

  const allowlistStart = dbText.indexOf("fn automation_request_method_for_kind");
  const allowlistEnd = dbText.indexOf("fn require_live_automation_authority", allowlistStart);
  if (allowlistStart < 0 || allowlistEnd <= allowlistStart) {
    return "missing guarded automation request-kind allowlist";
  }
  const allowlist = dbText.slice(allowlistStart, allowlistEnd);
  for (const kind of retiredCleanupKinds) {
    if (allowlist.includes(`"${kind}"`)) return `legacy cleanup kind ${kind} in generic request writer`;
  }
  return null;
}

const retiredCleanupSafeApiFixture = `
fn run_automation_method(method: AgentMethod) -> Result<(), String> {
  if automation_method_is_retired_cleanup_filing(&method) {
    return Err(RETIRED_CLEANUP_REQUEST_REFUSAL.to_string());
  }
  match method {
    hangar_agent::AgentMethod::RequestBackupProtected
    | hangar_agent::AgentMethod::RequestMoveToHolding
    | hangar_agent::AgentMethod::RequestPermanentDelete => Err(RETIRED_CLEANUP_REQUEST_REFUSAL.to_string()),
    _ => Ok(())
  }
}`;
const retiredCleanupSafeDbFixture = `
fn automation_request_method_for_kind(kind: &str) { match kind { "read_body" => (), _ => () } }
fn require_live_automation_authority() {}`;
if (
  retiredCleanupFilingViolation(retiredCleanupSafeApiFixture, retiredCleanupSafeDbFixture) !== null
  || retiredCleanupFilingViolation(
    retiredCleanupSafeApiFixture.replace("if automation_method_is_retired_cleanup_filing(&method)", "if false"),
    retiredCleanupSafeDbFixture
  ) === null
  || retiredCleanupFilingViolation(
    retiredCleanupSafeApiFixture.replace(
      "match method {",
      "match method {\n    hangar_agent::AgentMethod::RequestMoveToHolding => file_request(),"
    ),
    retiredCleanupSafeDbFixture
  ) === null
  || retiredCleanupFilingViolation(
    retiredCleanupSafeApiFixture,
    retiredCleanupSafeDbFixture.replace('"read_body" => ()', '"backup_protected" => (), "read_body" => ()')
  ) === null
) {
  throw new Error("The retired cleanup-filing guard doesn't catch its negative mutations.");
}

const hangarApiSource = fs.readFileSync(path.join(root, "crates/hangar-api/src/lib.rs"), "utf8");
const hangarDbSource = fs.readFileSync(path.join(root, "crates/hangar-db/src/lib.rs"), "utf8");
const retiredCleanupViolation = retiredCleanupFilingViolation(hangarApiSource, hangarDbSource);
if (retiredCleanupViolation) {
  throw new Error(`The cleanup inspection authority boundary is bypassable: ${retiredCleanupViolation}.`);
}

// A fake credential store is useful to debug spawned test binaries, but a
// shipped executable must have no environment- or filename-controlled path to
// it. Keep both runtime opt-ins inside the debug-only branch and make the
// release branch a literal `false`; this source guard complements the Rust unit
// test by proving the compile-time boundary itself did not drift.
function rustFunctionBody(text, signature) {
  const start = text.indexOf(signature);
  if (start < 0) return null;
  const structure = lexicalMask(text, true, true);
  const open = structure.indexOf("{", start + signature.length);
  if (open < 0) return null;
  let depth = 0;
  for (let index = open; index < structure.length; index += 1) {
    if (structure[index] === "{") depth += 1;
    if (structure[index] === "}" && --depth === 0) {
      return text.slice(open + 1, index);
    }
  }
  return null;
}

// CliRevocationVerify is a deliberately narrow exception to the authenticated
// CLI method set. Pin the whole boundary here so adding the enum to the positive
// allowlist cannot silently turn it into a credentialed command, a generic guest
// dispatch path, an operational-error oracle, or an MCP tool.
function cliRevocationGuestBoundaryViolation(cliArgsText, cliBrokerText, apiText, mcpText) {
  const parseBody = rustFunctionBody(cliArgsText, "fn parse_revocation(");
  if (!parseBody) return "missing fixed revocation parser";
  if (!/Command::guest_with_params\(\s*"revocation verify",\s*AgentMethod::CliRevocationVerify,/s.test(parseBody)) {
    return "revocation verification is not constructed as the fixed guest command";
  }
  if (parseBody.includes("Command::authenticated")) {
    return "revocation verification can load an authenticated command";
  }
  for (const required of [
    'format!("owner-qa:{profile}:")',
    ".strip_prefix(&expected_prefix)",
    "random.len() == 24",
    "byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)"
  ]) {
    if (!parseBody.includes(required)) return `revocation receipt parser lost ${required}`;
  }

  const brokerBody = rustFunctionBody(cliBrokerText, "pub(crate) fn invoke(");
  if (!brokerBody) return "missing CLI broker invoke boundary";
  const guestAt = brokerBody.indexOf("if !invocation.command.requires_authentication()");
  const credentialAt = brokerBody.indexOf("descriptor::credential_account(");
  if (guestAt < 0 || credentialAt < 0 || guestAt >= credentialAt) {
    return "guest dispatch no longer returns before Credential Manager access";
  }
  const guestDispatch = brokerBody.slice(guestAt, credentialAt);
  if (!guestDispatch.includes("token: None") || !guestDispatch.includes("return Ok(success_result(")) {
    return "guest dispatch is not token-free and terminal";
  }

  const apiBody = rustFunctionBody(apiText, "fn answer_automation_request(");
  if (!apiBody) return "missing automation request boundary";
  const proofAt = apiBody.indexOf("if request.method == hangar_agent::AgentMethod::CliRevocationVerify");
  const authenticatedTokenAt = apiBody.indexOf("let token = match request.token.as_deref()");
  if (proofAt < 0 || authenticatedTokenAt < 0 || proofAt >= authenticatedTokenAt) {
    return "revocation proof is no longer handled before authenticated dispatch";
  }
  const proofDispatch = apiBody.slice(proofAt, authenticatedTokenAt);
  const normalizedProofDispatch = proofDispatch.replace(/\r\n/g, "\n");
  for (const required of [
    "CLI_REVOCATION_PROOF_REFUSAL",
    "let db = match state.db() {\n            Ok(db) => db,\n            Err(_) => return refused(),\n        };",
    "if request.token.is_some()",
    "automation_verify_cli_revocation(",
    "Ok(false) | Err(_) => refused()"
  ]) {
    if (!normalizedProofDispatch.includes(required)) return `revocation proof boundary lost ${required}`;
  }

  const toolsBody = rustFunctionBody(mcpText, "fn tools()");
  if (!toolsBody) return "missing static MCP tool catalog";
  if (toolsBody.includes("AgentMethod::CliRevocationVerify")) {
    return "revocation proof became reachable from the MCP tool catalog";
  }
  return null;
}

const cliArgsSource = fs.readFileSync(path.join(root, "apps", "cli", "src", "args.rs"), "utf8");
const cliBrokerSource = fs.readFileSync(path.join(root, "apps", "cli", "src", "broker.rs"), "utf8");
const automationApiSource = fs.readFileSync(path.join(root, "crates", "hangar-api", "src", "lib.rs"), "utf8");
const mcpCatalogSource = fs.readFileSync(path.join(root, "crates", "hangar-mcp", "src", "lib.rs"), "utf8");
const cliRevocationBoundary = cliRevocationGuestBoundaryViolation(
  cliArgsSource,
  cliBrokerSource,
  automationApiSource,
  mcpCatalogSource
);
if (cliRevocationBoundary) {
  throw new Error(`The CLI owner-revocation guest boundary is unsafe: ${cliRevocationBoundary}.`);
}
const cliRevocationMutations = [
  [
    cliArgsSource.replace("Command::guest_with_params(", "Command::authenticated("),
    cliBrokerSource,
    automationApiSource,
    mcpCatalogSource
  ],
  [
    cliArgsSource.replace("random.len() == 24", "random.len() >= 1"),
    cliBrokerSource,
    automationApiSource,
    mcpCatalogSource
  ],
  [
    cliArgsSource,
    cliBrokerSource.replace(
      "if !invocation.command.requires_authentication()",
      "if invocation.command.requires_authentication()"
    ),
    automationApiSource,
    mcpCatalogSource
  ],
  [
    cliArgsSource,
    cliBrokerSource,
    automationApiSource.replace(
      /let db = match state\.db\(\) \{\r?\n\s+Ok\(db\) => db,\r?\n\s+Err\(_\) => return refused\(\),\r?\n\s+\};/,
      "let db = match state.db() { Ok(db) => db, Err(error) => return AgentResponse::failure(request_id, error) };"
    ),
    mcpCatalogSource
  ],
  [
    cliArgsSource,
    cliBrokerSource,
    automationApiSource,
    mcpCatalogSource.replace("method: AgentMethod::CommentsList", "method: AgentMethod::CliRevocationVerify")
  ]
];
for (const [index, mutation] of cliRevocationMutations.entries()) {
  if (cliRevocationGuestBoundaryViolation(...mutation) === null) {
    throw new Error(`The CLI owner-revocation guest guard misses planted boundary regression ${index + 1}.`);
  }
}

function fakeVaultReleaseGuardViolation(text) {
  if (!/#\[cfg\(any\(debug_assertions, test\)\)\]\s*pub const FAKE_VAULT_ENV\s*:/.test(text)) {
    return "the fake-vault environment name is present outside debug/test cfg";
  }
  const body = rustFunctionBody(text, "pub fn uses_fake_vault() -> bool");
  if (!body) return "uses_fake_vault could not be parsed";
  const debugGate = "#[cfg(all(not(test), debug_assertions))]";
  const releaseGate = "#[cfg(all(not(test), not(debug_assertions)))]";
  const debugStart = body.indexOf(debugGate);
  const releaseStart = body.indexOf(releaseGate);
  if (debugStart < 0 || releaseStart < 0 || releaseStart <= debugStart) {
    return "missing separate debug and release fake-vault branches";
  }
  const debugBranch = body.slice(debugStart, releaseStart);
  const releaseBranch = body.slice(releaseStart);
  if (
    !debugBranch.includes("std::env::var(FAKE_VAULT_ENV)")
    || !debugBranch.includes("is_cargo_test_binary(&exe)")
    || !debugBranch.includes("fake_vault_runtime_opt_in_allowed(")
  ) {
    return "a fake-vault runtime opt-in escaped the debug-only branch";
  }
  if (!/^#\[cfg\(all\(not\(test\), not\(debug_assertions\)\)\)\]\s*\{\s*false\s*\}\s*$/s.test(releaseBranch.trim())) {
    return "the release fake-vault branch is not a literal false";
  }
  const envReads = body.match(/std::env::var\(FAKE_VAULT_ENV\)/g) ?? [];
  const executableNameChecks = body.match(/is_cargo_test_binary\(&exe\)/g) ?? [];
  if (envReads.length !== 1 || executableNameChecks.length !== 1) {
    return "unexpected additional fake-vault runtime opt-in";
  }
  return null;
}

const fakeVaultFile = path.join(root, "crates", "hangar-credentials", "src", "vault.rs");
const fakeVaultSource = fs.readFileSync(fakeVaultFile, "utf8");
if (fakeVaultReleaseGuardViolation(fakeVaultSource) !== null) {
  throw new Error(`The Credential Manager release boundary is unsafe: ${fakeVaultReleaseGuardViolation(fakeVaultSource)}`);
}
for (const planted of [
  fakeVaultSource.replace(
    "#[cfg(all(not(test), not(debug_assertions)))]\n    {\n        false\n    }",
    "#[cfg(all(not(test), not(debug_assertions)))]\n    {\n        std::env::var(FAKE_VAULT_ENV).is_ok()\n    }"
  ),
  fakeVaultSource.replace(
    "#[cfg(all(not(test), debug_assertions))]",
    "#[cfg(not(test))]"
  ),
  fakeVaultSource.replace(
    "#[cfg(any(debug_assertions, test))]\npub const FAKE_VAULT_ENV",
    "pub const FAKE_VAULT_ENV"
  )
]) {
  if (fakeVaultReleaseGuardViolation(planted) === null) {
    throw new Error("The fake-vault release guard misses a planted runtime opt-in.");
  }
}

function walk(dir, acc = []) {
  if (!fs.existsSync(dir)) return acc;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (["node_modules", "target", "dist", ".git"].includes(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, acc);
    else if (/\.(rs|ts|tsx|js|mjs|json|toml|html|css)$/.test(entry.name)) acc.push(full);
  }
  return acc;
}

// Lex comments instead of treating every `//` as a comment. URLs and paths in
// strings must not hide executable code later on the same line. The structural
// variant also masks strings when locating the end of a cfg-gated Rust item.
function lexicalMask(text, maskStrings = false, rust = false) {
  const chars = text.split("");
  let state = "code";
  let quote = "";
  let blockDepth = 0;
  let rawHashes = 0;
  const blank = (index) => { if (chars[index] !== "\n") chars[index] = " "; };
  for (let index = 0; index < chars.length; index += 1) {
    const current = text[index];
    const next = text[index + 1];
    if (state === "line") {
      if (current === "\n") state = "code";
      else blank(index);
      continue;
    }
    if (state === "block") {
      if (current === "/" && next === "*") { blank(index++); blank(index); blockDepth += 1; continue; }
      if (current === "*" && next === "/") {
        blank(index++); blank(index);
        if (--blockDepth === 0) state = "code";
        continue;
      }
      blank(index);
      continue;
    }
    if (state === "raw") {
      if (current === '"' && text.slice(index + 1, index + 1 + rawHashes) === "#".repeat(rawHashes)) {
        if (maskStrings) for (let offset = 0; offset <= rawHashes; offset += 1) blank(index + offset);
        index += rawHashes;
        state = "code";
      } else if (maskStrings) blank(index);
      continue;
    }
    if (state === "string") {
      if (maskStrings) blank(index);
      if (current === "\\" && next !== undefined) {
        if (maskStrings) blank(index + 1);
        index += 1;
      } else if (current === quote) {
        state = "code";
      }
      continue;
    }
    if (current === "/" && next === "/") {
      blank(index++); blank(index); state = "line"; continue;
    }
    if (current === "/" && next === "*") {
      blank(index++); blank(index); state = "block"; blockDepth = 1; continue;
    }
    const raw = text.slice(index).match(/^r(#{0,8})"/u);
    if (raw && (index === 0 || !/[A-Za-z0-9_]/u.test(text[index - 1]))) {
      rawHashes = raw[1].length;
      if (maskStrings) for (let offset = 0; offset < raw[0].length; offset += 1) blank(index + offset);
      index += raw[0].length - 1;
      state = "raw";
      continue;
    }
    const lifetime = rust && current === "'" ? /^'([A-Za-z_][A-Za-z0-9_]*)/u.exec(text.slice(index)) : null;
    const rustLifetime = lifetime && text[index + 1 + lifetime[1].length] !== "'";
    if (current === '"' || current === "`" || (current === "'" && !rustLifetime)) {
      quote = current;
      state = "string";
      if (maskStrings) blank(index);
    }
  }
  if (state === "block" || state === "raw" || state === "string") {
    // An unclosed lexical construct is not a reason to hide the rest of a file.
    // Fail closed so malformed source cannot make the static proof green.
    throw new Error("Unclosed source comment or string in forbidden-code check.");
  }
  return chars.join("");
}

function stripComments(text, rust = false) { return lexicalMask(text, false, rust); }

// A cfg attribute that gates an item to a connector-only feature. Local/core builds never enable
// these features, so any item behind such a gate is compile-absent from those binaries —
// exactly what the agent/MCP surface ban is protecting. The shared Tauri entry point (main.rs)
// legitimately hosts these commands behind the gate; an UN-gated agent/MCP reference is still a
// real finding and is left intact for the scan to catch.
//
// Only a cfg that REQUIRES a connector feature counts: `not(feature = "agent_automation")` is
// compiled precisely in Local, and `any(feature = "agent_automation", feature = "x")` compiles
// whenever `x` is on, so both stay visible to the scan. The predicate is evaluated with every
// connector feature off and every other atom unknown (three-valued): only a definite `false`
// strips the item.
const CONNECTOR_FEATURES = new Set(["agent_automation", "mcp"]);
const CFG_LINE = /^\s*#\[\s*cfg\((.*)\)\s*\]\s*$/;

function parseCfgPredicate(src) {
  let pos = 0;
  const skip = () => {
    while (pos < src.length && /\s/.test(src[pos])) pos += 1;
  };
  const parse = () => {
    skip();
    const ident = /^[A-Za-z_][A-Za-z0-9_]*/.exec(src.slice(pos));
    if (!ident) throw new Error(`cfg: unexpected input at ${pos}: ${src}`);
    pos += ident[0].length;
    skip();
    const name = ident[0];
    if (src[pos] === "(") {
      pos += 1;
      const args = [];
      skip();
      while (src[pos] !== ")") {
        args.push(parse());
        skip();
        if (src[pos] === ",") pos += 1;
        skip();
        if (pos >= src.length) throw new Error(`cfg: unbalanced: ${src}`);
      }
      pos += 1;
      return { op: name, args };
    }
    if (src[pos] === "=") {
      pos += 1;
      skip();
      const value = /^"([^"]*)"/.exec(src.slice(pos));
      if (!value) throw new Error(`cfg: expected string at ${pos}: ${src}`);
      pos += value[0].length;
      return { key: name, value: value[1] };
    }
    return { key: name };
  };
  const node = parse();
  skip();
  if (pos !== src.length) throw new Error(`cfg: trailing input: ${src}`);
  return node;
}

// true / false / undefined (unknown), with every connector feature off.
function evalWithoutConnector(node) {
  if (node.op === "not") {
    const v = evalWithoutConnector(node.args[0]);
    return v === undefined ? undefined : !v;
  }
  if (node.op === "all") {
    const vs = node.args.map(evalWithoutConnector);
    if (vs.includes(false)) return false;
    return vs.every((v) => v === true) ? true : undefined;
  }
  if (node.op === "any") {
    const vs = node.args.map(evalWithoutConnector);
    if (vs.includes(true)) return true;
    return vs.every((v) => v === false) ? false : undefined;
  }
  if (node.key === "feature" && CONNECTOR_FEATURES.has(node.value)) return false;
  return undefined;
}

function isConnectorGate(line) {
  const m = CFG_LINE.exec(line);
  if (!m || !/feature\s*=\s*"(?:agent_automation|mcp)"/.test(m[1])) return false;
  try {
    return evalWithoutConnector(parseCfgPredicate(m[1])) === false;
  } catch {
    return false; // unparseable: never hide anything from the scan
  }
}

// Drop every item gated by a connector-only feature so the agent/MCP text scan mirrors what the
// base compiler emits. Balances () [] {} so multi-line fns and the gated `invoke_handler(
// generate_handler![ … ])` registration block are consumed in full.
function stripConnectorGatedItems(text) {
  const lines = text.split("\n");
  const structure = lexicalMask(text, true, true).split("\n");
  const out = [];
  let i = 0;
  while (i < lines.length) {
    if (!isConnectorGate(lines[i])) {
      out.push(lines[i]);
      i += 1;
      continue;
    }
    i += 1; // drop the cfg gate line
    while (i < lines.length && /^\s*#\[/.test(lines[i])) i += 1; // drop further attributes
    let brace = 0;
    let group = 0;
    let openedBrace = false;
    let done = false;
    while (i < lines.length && !done) {
      for (const ch of structure[i]) {
        if (ch === "{") {
          brace += 1;
          openedBrace = true;
        } else if (ch === "}") {
          brace -= 1;
        } else if (ch === "(" || ch === "[") {
          group += 1;
        } else if (ch === ")" || ch === "]") {
          group -= 1;
        } else if (ch === ";" && !openedBrace && brace === 0 && group === 0) {
          done = true; // statement item (e.g. the gated invoke_handler call) ends here
        }
      }
      i += 1;
      if (openedBrace && brace === 0) done = true; // block item (fn) ends at its closing brace
    }
  }
  return out.join("\n");
}

// Recovery renders historical operation-kind values from the local journal.
// A switch label is inert data vocabulary, not an executor or IPC command. Remove
// only that exact label shape: a call (`permanent_delete()`), an invoke string, or
// any second occurrence in the case body remains visible to the denied pattern.
function stripReadOnlyMutationDisplayLabels(text) {
  return text.replace(/\bcase\s+["']permanent_delete["']\s*:/g, "case \"<historical-delete-kind>\":");
}

function sourceForCheck(text, message, rel = "") {
  if (message === "agent IPC/MCP surface") {
    const rust = rel.endsWith(".rs") || text.includes("#[cfg(");
    try {
      const uncommented = stripComments(text, rust);
      return rust ? stripConnectorGatedItems(uncommented) : uncommented;
    } catch {
      // A malformed or unsupported lexical shape must not hide anything.
      return text;
    }
  }
  if (message === "mutation or execution command") {
    return stripReadOnlyMutationDisplayLabels(text);
  }
  if (message !== "telemetry or analytics") return text;
  return text
    .replace(/\bno\s+(?:network\s+or\s+)?telemetry\b/gi, "")
    .replace(/\bwithout\s+telemetry\b/gi, "")
    .replace(/\bnever\s+sends?\s+telemetry\b/gi, "");
}

function isDeniedPatternException(rel, message) {
  if (
    message === "mutation or execution command"
    && (rel === mutationCrateDir || rel.startsWith(`${mutationCrateDir}${path.sep}`) || rel === mutationApiFile)
  ) return true;
  if (message !== "agent IPC/MCP surface") return false;
  return agentSurfaceDirs.some((dir) => rel === dir || rel.startsWith(`${dir}${path.sep}`))
    || agentSurfaceFiles.includes(rel)
    || aiToolKnowledgeFiles.includes(rel)
    || connectorRehearsalFixtureFiles.includes(rel)
    || protectedMarkerKnowledgeFiles.includes(rel);
}

// Guard the narrow presentation exception itself. These assertions make the
// security check fail if a future refactor accidentally hides executable forms.
const mutationPattern = deniedPatterns.find(({ message }) => message === "mutation or execution command")?.pattern;
if (
  !mutationPattern
  || mutationPattern.test(sourceForCheck('case "permanent_delete": return "label";', "mutation or execution command"))
  || !mutationPattern.test(sourceForCheck("permanent_delete()", "mutation or execution command"))
  || !mutationPattern.test(sourceForCheck('invoke("permanent_delete")', "mutation or execution command"))
) {
  throw new Error("The read-only mutation display-label exception is broader than intended.");
}

// Guard the connector-gate exception: only a cfg that requires a connector feature may hide
// an item. Code compiled in Local (not(...), or an any(...) with a non-connector arm) must
// still be scanned.
const agentPattern = deniedPatterns.find(({ message }) => message === "agent IPC/MCP surface")?.pattern;
const agentHit = (src) => agentPattern.test(sourceForCheck(src, "agent IPC/MCP surface"));
if (
  !agentPattern
  || agentHit('#[cfg(feature = "agent_automation")]\nfn a() { agent_register(); }\n')
  || agentHit('#[cfg(all(windows, feature = "agent_automation"))]\nfn a() { agent_register(); }\n')
  || agentHit('#[cfg(any(feature = "agent_automation", feature = "mcp"))]\nmod mcp;\n')
  || !agentHit('#[cfg(not(feature = "agent_automation"))]\nfn a() { agent_register(); }\n')
  || !agentHit('    #[cfg(not(feature = "agent_automation"))]\n    {\n        mcp::start();\n    }\n')
  || !agentHit('#[cfg(all(feature = "mutation", not(feature = "agent_automation")))]\nfn a() { agent_register(); }\n')
  || !agentHit('#[cfg(any(feature = "agent_automation", feature = "local_intelligence"))]\nmod mcp;\n')
  || !agentHit('#[cfg(not(all(windows, feature = "agent_automation")))]\nfn a() { agent_register(); }\n')
  || !agentHit('const url = "https://local.example"; agent_register();')
  || !agentHit('#[cfg(feature = "agent_automation")]\nfn a() { let decoy = "{"; }\nagent_register();')
) {
  throw new Error("The connector cfg-gate exception hides code that compiles without the connector feature.");
}

// Guard the protected-marker exception itself. The file may name MCP markers,
// but executable networking, mutation and telemetry patterns must still fail.
const protectedMarkerFile = path.normalize("crates/hangar-protect/src/lib.rs");
const protectedMarkerCases = [
  ["browser fetch call", "fetch(target)"],
  ["raw network socket", "TcpStream::connect(target)"],
  ["mutation or execution command", "plan_execute()"],
  ["telemetry or analytics", "telemetry::emit(event)"],
];
if (!isDeniedPatternException(protectedMarkerFile, "agent IPC/MCP surface")) {
  throw new Error("The protected-marker knowledge exception is missing.");
}
for (const [message, source] of protectedMarkerCases) {
  const denied = deniedPatterns.find((entry) => entry.message === message);
  if (!denied?.pattern.test(sourceForCheck(source, message)) || isDeniedPatternException(protectedMarkerFile, message)) {
    throw new Error(`The protected-marker exception improperly hides ${message}.`);
  }
}

for (const rootName of scanRoots) {
  for (const file of walk(path.join(root, rootName))) {
    const rel = path.normalize(path.relative(root, file));
    if (allowedFiles.has(rel)) continue;
    const text = fs.readFileSync(file, "utf8");
    const connectorDelete = connectorDeleteViolation(rel, text);
    if (connectorDelete) {
      throw new Error(`${rel} contains forbidden Review & clean delete command in a connected-app crate: ${connectorDelete}`);
    }
    const cliAuthority = cliAuthoritySymbolViolation(rel, text);
    if (cliAuthority) {
      throw new Error(`${rel} contains a method or symbol outside the fixed CLI authority allowlist: ${cliAuthority}`);
    }
    if (rel === path.normalize("apps/cli/src/args.rs")) {
      const flagViolation = cliForbiddenFlagContractViolation(text);
      if (flagViolation) {
        throw new Error(`${rel} breaks the fixed dangerous-flag refusal contract: ${flagViolation}`);
      }
    }
    for (const { pattern, message } of deniedPatterns) {
      let source;
      try { source = sourceForCheck(text, message, rel); }
      catch { throw new Error(`${rel} could not be parsed for the forbidden-code check.`); }
      const matches = source.match(pattern);
      if (!matches) continue;
      if (isDeniedPatternException(rel, message)) continue;
      throw new Error(`${rel} contains forbidden ${message}: ${matches[0]}`);
    }
  }
}

console.log("No forbidden outbound, mutation, remote Git, updater, telemetry, or agent IPC code found.");
