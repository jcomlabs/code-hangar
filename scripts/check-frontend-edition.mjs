import fs from "node:fs";
import path from "node:path";

const root = process.cwd();
const edition = (process.argv[2] || "").trim().toLowerCase();
// Packaging checks its immutable snapshot, not a concurrently rebuilt worktree.
const dist = process.argv[3] ? path.resolve(process.argv[3]) : path.resolve(root, "dist");
const tauriConfig = JSON.parse(fs.readFileSync(path.join(root, "src-tauri", "tauri.conf.json"), "utf8"));
const connectorConfig = JSON.parse(fs.readFileSync(path.join(root, "src-tauri", "tauri.connector.conf.json"), "utf8"));

if (!new Set(["local", "connector"]).has(edition)) {
  throw new Error(`Expected an explicit frontend edition argument: local or connector; received '${edition || "none"}'.`);
}
if (!fs.existsSync(dist)) {
  throw new Error(`Frontend bundle does not exist: ${dist}`);
}
if (tauriConfig.build?.beforeBuildCommand !== "npm run build:local") {
  throw new Error("The base Tauri config must select the Local frontend build explicitly.");
}
if (connectorConfig.build?.beforeBuildCommand !== "npm run build:connector") {
  throw new Error("The Connector Tauri override must select the Connector frontend build explicitly.");
}

function collectFiles(dir, files = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) collectFiles(full, files);
    else if (/\.(?:css|html|js)$/i.test(entry.name)) files.push(full);
  }
  return files;
}

const files = collectFiles(dist);
const relativeNames = files.map((file) => path.relative(dist, file).replaceAll("\\", "/"));
const bundleText = files.map((file) => fs.readFileSync(file, "utf8")).join("\n");
const maxJavaScriptChunkBytes = 500_000;
const oversizedJavaScriptChunks = files
  .filter((file) => file.endsWith(".js") && fs.statSync(file).size > maxJavaScriptChunkBytes)
  .map((file) => `${path.relative(dist, file).replaceAll("\\", "/")} (${fs.statSync(file).size} bytes)`);

if (oversizedJavaScriptChunks.length > 0) {
  throw new Error(`Frontend JavaScript chunks exceed 500 kB: ${oversizedJavaScriptChunks.join(", ")}.`);
}

const connectorChunkNames = [/AiAssist/i, /ProjectAiSummary/i, /RewriteDialog/i, /RecapAiLayer/i, /connectorApi/i, /DecisionProvider/i];
const connectorMarkers = [
  "api.openai.com",
  "gpt-5.6",
  "api.anthropic.com",
  "openrouter.ai",
  // Visible names and phrases of the Connector's own AI features. This built-bundle check is
  // the real guard for the Local edition: under vitest MODE is "test", which every module treats
  // as the Connector, so the vitest lists only see Local text where a test re-imports a module
  // in the Local mode or renders a component with connectorBuild=false.
  // Keep these in step with OWN_AI_BUNDLE_MARKERS in
  // apps/desktop/src/__tests__/base-ai-cleanliness.test.ts (that test fails when one is missing here).
  // Each one must also stay present in the Connector bundle, or the Connector check below fails.
  "Explain with AI",
  "Summarize with AI",
  "connected AI apps",
  "Connected AI apps",
  "Suggest a change",
  "Jev ",
  "Jev-compatible",
  "Second opinion",
  "General AI",
  "Pause all AI changes",
  "Let AI apps",
  "sent to AI",
  "sending to AI",
  "AI settings",
  "AI and system",
  "AI Connector",
  "ai_provider_get",
  "api.typesafe.ai",
  "decision_provider_key_set",
  "decision_provider_get",
  "decision_provider_set",
  "jev_openrouter",
  "decision_provider_preview",
  "decision_provider_send",
  "ai_explain_file",
  "ai_review_file",
  "ai_send_disclosure",
  "ai_read_stream",
  "ai_local_discover",
  "ai_usage_status",
  "ai_usage_set_soft_cap",
  "ai_usage_reset",
  "ai_walkthrough_preview",
  "ai_walkthrough_file",
  "ai_follow_up_preview",
  "ai_follow_up",
  "ai_glossary_state",
  "ai_annotations_for_node",
  "ai_change_set_preview",
  "ai_narrate_session_changes",
  "ai_explain_change",
  "ai_review_change_set",
  "ai_rewrite_text",
  "apply_ai_suggestion",
  "ai_edit_sessions_for_node",
  "undo_ai_edit_session",
  "ai_summarize_project",
  "ai_summarize_project_preview",
  "ai_summarize_project_disclosure",
  "mcp_appconfig_register",
  "agent_request_resolve",
  "automation_register",
  "automation_cli_pair",
  "Use Code Hangar from the command line",
  // Keys set up by an AI and the first-time Second opinion offer:
  // AI Connector only, so Local carries no trace of either.
  "key_import_found",
  "key_import_accept",
  // General AI's options side by side, switched with one click.
  "ai_general_options_get",
  "ai_general_option_use",
  "ai_key_use_for_online",
  "Keys found in Windows Credential Manager",
  "Want a second opinion before removing files",
  // Delete when a link keeps every file: the ask about that link and the way past it after a Yes
  //. Local shows only the plain explanation.
  "ask for a second opinion about this link",
  "Check the files, keeping only the link",
  "Nothing is deleted until you confirm the delete separately."
];

// Browser-only rehearsal fixtures must never reach a shipped bundle of EITHER edition.
// connectorFixtures.ts is imported solely behind `import.meta.env.DEV` in connectorApi.ts; its
// virtual host paths and fake pipe name are the markers. This is the runtime proof that backs
// the narrow naming exception for that file in scripts/check-no-forbidden-code.mjs.
const devOnlyRehearsalChunkNames = [/connectorFixtures/i];
const devOnlyRehearsalMarkers = ["CodeHangar-QA-VIRTUAL", "QA-NOT-A-REAL-ENDPOINT"];
const leakedRehearsalChunks = relativeNames.filter((name) => devOnlyRehearsalChunkNames.some((pattern) => pattern.test(name)));
const leakedRehearsalMarkers = devOnlyRehearsalMarkers.filter((marker) => bundleText.includes(marker));
if (leakedRehearsalChunks.length > 0 || leakedRehearsalMarkers.length > 0) {
  throw new Error(
    `${edition} frontend contains DEV-only rehearsal fixtures. Chunks: ${leakedRehearsalChunks.join(", ") || "none"}. ` +
      `Markers: ${leakedRehearsalMarkers.join(", ") || "none"}.`
  );
}

// A release bundle of EITHER edition must be a production build. Vite sets
// import.meta.env.DEV from NODE_ENV, so a shell with NODE_ENV=development would build a
// bundle that logs every caught error raw (paths and document text included). The raw
// log's own text is the marker; a production build drops it with its branch
// (keepCaughtErrorsOutOfLogs in apps/desktop/src/ErrorBoundary.tsx).
const devOnlyLogMarkers = ["Code Hangar development build: raw caught error"];
const leakedLogMarkers = devOnlyLogMarkers.filter((marker) => bundleText.includes(marker));
if (leakedLogMarkers.length > 0) {
  throw new Error(
    `${edition} frontend was built as a development build: it logs caught errors raw. ` +
      `Rebuild without NODE_ENV=development. Markers: ${leakedLogMarkers.join(", ")}.`
  );
}

if (edition === "local") {
  const leakedChunks = relativeNames.filter((name) => connectorChunkNames.some((pattern) => pattern.test(name)));
  const leakedMarkers = connectorMarkers.filter((marker) => bundleText.includes(marker));
  if (leakedChunks.length > 0 || leakedMarkers.length > 0) {
    throw new Error(
      `Local frontend contains Connector artifacts. Chunks: ${leakedChunks.join(", ") || "none"}. ` +
      `Markers: ${leakedMarkers.join(", ") || "none"}.`
    );
  }
  console.log(`Local frontend isolation passed (${files.length} text assets; no Connector chunks, endpoints, or IPC commands).`);
} else {
  const missingChunks = connectorChunkNames.filter((pattern) => !relativeNames.some((name) => pattern.test(name)));
  const missingMarkers = connectorMarkers.filter((marker) => !bundleText.includes(marker));
  if (missingChunks.length > 0 || missingMarkers.length > 0) {
    throw new Error(
      `Connector frontend is incomplete. Missing chunks: ${missingChunks.map(String).join(", ") || "none"}. ` +
      `Missing markers: ${missingMarkers.join(", ") || "none"}.`
    );
  }
  console.log(`Connector frontend capability check passed (${files.length} text assets).`);
}
