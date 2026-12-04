import { Channel } from "@tauri-apps/api/core";
import { api, call, createLazyAsyncApi, hasTauriRuntime, optionalCommand } from "./api";
import { browserConnectorAcceptanceScenario } from "./connectorAcceptance";
import type {
  ResolveInputs,
  AgentActionRequest,
  AiExplainPreview,
  AiRequestSettings,
  AiPrivateGrant,
  AiPurgeItem,
  AiKeyEntryItem,
  AiPurgeOutcome,
  AiFollowUpResult,
  AiGlossaryState,
  AiEditSessionSummary,
  AiProjectSummary,
  AiLocalProviderCandidate,
  AiProviderConfig,
  AiSendDisclosure,
  AiRewriteProposal,
  AiSuggestionApplyResult,
  AiUsageStatus,
  AiWalkthroughPreview,
  AiAppActionRunning,
  AiAppShow,
  AutomationActivityEntry,
  AutomationAgentSummary,
  AutomationCliPairing,
  AutomationCredential,
  AutomationReadGrant,
  AutomationStatus,
  CodeAnnotation,
  ConnectedAppStatus,
  EditSnapshotRestoreResult,
  GeneralAiOptionsView,
  RecapAiSourceMode
} from "./types";

const unavailable = async (): Promise<never> => {
  throw new Error("This version of Code Hangar doesn't include this AI feature.");
};

/** Outside the desktop (browser rehearsal, tests): the notices switch, on by default. */
let rehearsalHiddenNotices = true;

const connectorFixtureApi = createLazyAsyncApi<ReturnType<typeof import("./connectorFixtures")["createConnectorFixtureApi"]>>(async () => {
  // Keep the fixture import outside production bundles, as well as native runs.
  const scenario = browserConnectorAcceptanceScenario();
  if (!import.meta.env.DEV || !scenario) return unavailable();
  const fixture = await import("./connectorFixtures");
  return fixture.createConnectorFixtureApi(scenario, (await api.projectsList()).map((project) => project.id));
});

function connectorRehearsal<T>(run: () => Promise<T>, otherwise: () => Promise<T> = unavailable): Promise<T> {
  return browserConnectorAcceptanceScenario() ? run() : otherwise();
}

const browserFixtureProvider: AiProviderConfig = {
  mode: "local",
  baseUrl: "http://127.0.0.1:11434/v1",
  model: "fixture-local-model",
  format: "chat_completions"
};

function browserFixtureUsage(projectedInputTokens = 0, projectedOutputTokens = 0): AiUsageStatus {
  const estimatedInputTokens = 2_400;
  const estimatedOutputTokens = 600;
  const estimatedTotalTokens = estimatedInputTokens + estimatedOutputTokens;
  const softCapTokens = 10_000;
  const projectedTotalTokens = estimatedTotalTokens + projectedInputTokens + projectedOutputTokens;
  return {
    sessionStartedUnix: 1_783_990_800,
    requestCount: 3,
    estimatedInputTokens,
    estimatedOutputTokens,
    estimatedTotalTokens,
    softCapTokens,
    remainingTokens: Math.max(0, softCapTokens - estimatedTotalTokens),
    overSoftCap: false,
    projectedTotalTokens,
    wouldExceedSoftCap: projectedTotalTokens > softCapTokens,
    projectedOutputAllowance: projectedOutputTokens
  };
}

export const AI_USAGE_CHANGED_EVENT = "codehangar-ai-usage-changed";

function notifyAiUsageChanged(): void {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(AI_USAGE_CHANGED_EVENT));
}

async function metered<T>(operation: Promise<T>): Promise<T> {
  try {
    return await operation;
  } finally {
    notifyAiUsageChanged();
  }
}

export const connectorApi = {
  automationStatus: () => optionalCommand<AutomationStatus>("automation_status", undefined, () => connectorRehearsal(() => connectorFixtureApi.automationStatus(), async () => ({
    enabled: false,
    endpoint: null,
    protocol: null,
    registeredAgents: 0,
    message: "This version of Code Hangar doesn't include manual tool setup."
  }))),
  automationAgents: () => optionalCommand<AutomationAgentSummary[]>("automation_agents", undefined, () => connectorRehearsal(() => connectorFixtureApi.automationAgents(), async () => [])),
  automationRegister: (name: string, scopes: string[], projectIds: number[]) =>
    call<AutomationCredential>("automation_register", { name, scopes, projectIds }, () => connectorRehearsal(() => connectorFixtureApi.automationRegister(name, scopes, projectIds))),
  automationCliPair: (profile: string, scopes: string[], projectIds: number[]) =>
    call<AutomationCliPairing>("automation_cli_pair", { profile, scopes, projectIds }, () => connectorRehearsal(() => connectorFixtureApi.automationCliPair(profile, scopes, projectIds))),
  automationRevoke: (agentId: number) => call<boolean>("automation_revoke", { agentId }, () => connectorRehearsal(() => connectorFixtureApi.automationRevoke(agentId))),
  automationForgetRevoked: (agentId: number) => call<boolean>("automation_forget_revoked", { agentId }, () => connectorRehearsal(() => connectorFixtureApi.automationForgetRevoked(agentId))),
  automationGrantRead: (agentId: number, nodeId: number, minutes = 10) =>
    call<AutomationReadGrant>("automation_grant_read", { agentId, nodeId, minutes }, () => connectorRehearsal(() => connectorFixtureApi.automationGrantRead(agentId, nodeId, minutes))),
  automationActivity: (limit = 100) => optionalCommand<AutomationActivityEntry[]>("automation_activity", { limit }, () => connectorRehearsal(() => connectorFixtureApi.automationActivity(limit), async () => [])),
  automationActivityForApp: (agentId: number, limit = 100) => optionalCommand<AutomationActivityEntry[]>("automation_activity_for_app", { agentId, limit }, () => connectorRehearsal(async () => (await connectorFixtureApi.automationActivity(1000)).filter((entry) => entry.agentId === agentId).slice(0, limit), async () => [])),
  aiAppActionsRunning: () => optionalCommand<AiAppActionRunning[]>("ai_app_actions_running", undefined, async () => []),
  aiAppActionStop: (id: number) => call<boolean>("ai_app_action_stop", { id }, async () => false),
  aiAppShowTake: () => optionalCommand<AiAppShow[]>("ai_app_show_take", undefined, async () => []),
  aiHiddenNoticesEnabled: () => optionalCommand<boolean>("ai_hidden_notices_enabled", undefined, async () => rehearsalHiddenNotices),
  setAiHiddenNoticesEnabled: (enabled: boolean) => call<void>("set_ai_hidden_notices_enabled", { enabled }, async () => { rehearsalHiddenNotices = enabled; }),
  commentWriteEnabled: () => optionalCommand<boolean>("comment_write_enabled", undefined, () => connectorRehearsal(() => connectorFixtureApi.commentWriteEnabled(), async () => false)),
  setCommentWriteEnabled: (enabled: boolean) => optionalCommand<void>("set_comment_write_enabled", { enabled }, () => connectorRehearsal(() => connectorFixtureApi.setCommentWriteEnabled(enabled), async () => undefined)),
  mcpFullControlEnabled: () => optionalCommand<boolean>("mcp_full_control_enabled", undefined, () => connectorRehearsal(() => connectorFixtureApi.mcpFullControlEnabled(), async () => false)),
  setMcpFullControlEnabled: (enabled: boolean) => optionalCommand<void>("set_mcp_full_control_enabled", { enabled }, () => connectorRehearsal(() => connectorFixtureApi.setMcpFullControlEnabled(enabled), async () => undefined)),
  aiKeyEntryPrompt: (requestId: number) => call<string>("ai_key_entry_prompt", { requestId }, () => connectorRehearsal(() => connectorFixtureApi.aiKeyEntryPrompt(requestId))),
  aiKeyEntryQueue: () => optionalCommand<AiKeyEntryItem[]>("ai_key_entry_queue", undefined, () => connectorRehearsal(() => connectorFixtureApi.aiKeyEntryQueue(), async () => [])),
  aiPurgeQueue: () => optionalCommand<AiPurgeItem[]>("ai_purge_queue", undefined, () => connectorRehearsal(() => connectorFixtureApi.aiPurgeQueue(), async () => [])),
  aiPurgeSettle: () => call<number>("ai_purge_settle", undefined, () => connectorRehearsal(() => connectorFixtureApi.aiPurgeSettle())),
  aiPurgeDeleteBackups: (requestIds: number[]) => call<AiPurgeOutcome>("ai_purge_delete_backups", { requestIds }, () => connectorRehearsal(() => connectorFixtureApi.aiPurgeDeleteBackups(requestIds))),
  aiPurgeWithoutAsking: () => optionalCommand<boolean>("ai_purge_without_asking", undefined, () => connectorRehearsal(() => connectorFixtureApi.aiPurgeWithoutAsking(), async () => false)),
  setAiPurgeWithoutAsking: (enabled: boolean) => call<boolean>("set_ai_purge_without_asking", { enabled }, () => connectorRehearsal(() => connectorFixtureApi.setAiPurgeWithoutAsking(enabled))),
  aiPrivateGrants: () => optionalCommand<AiPrivateGrant[]>("ai_private_grants", undefined, () => connectorRehearsal(() => connectorFixtureApi.aiPrivateGrants(), async () => [])),
  aiPrivateGrantStop: (grantId: number) => call<boolean>("ai_private_grant_stop", { grantId }, () => connectorRehearsal(() => connectorFixtureApi.aiPrivateGrantStop(grantId))),
  aiRequestSettings: () => optionalCommand<AiRequestSettings>("ai_request_settings", undefined, () => connectorRehearsal(() => connectorFixtureApi.aiRequestSettings(), async () => ({ backupFolder: null, recoveryFolder: null, moveDeleteInList: false }))),
  // The folder change is confirmed in Windows, showing the current and the new folder.
  setAiRequestFolder: (setting: "backup_folder" | "recovery_folder", folder: string) => call<AiRequestSettings>("set_ai_request_folder", { setting, folder }, () => connectorRehearsal(() => connectorFixtureApi.setAiRequestFolder(setting, folder))),
  setAiMoveDeleteInList: (inList: boolean) => call<AiRequestSettings>("set_ai_move_delete_in_list", { inList }, () => connectorRehearsal(() => connectorFixtureApi.setAiMoveDeleteInList(inList))),
  mcpReadOnlyMode: () => optionalCommand<boolean>("mcp_read_only_mode", undefined, () => connectorRehearsal(() => connectorFixtureApi.mcpReadOnlyMode(), async () => false)),
  setMcpReadOnlyMode: (enabled: boolean) => optionalCommand<void>("set_mcp_read_only_mode", { enabled }, () => connectorRehearsal(() => connectorFixtureApi.setMcpReadOnlyMode(enabled), async () => undefined)),
  connectedAppStatus: () => optionalCommand<ConnectedAppStatus[]>("mcp_appconfig_status", undefined, () => connectorRehearsal(() => connectorFixtureApi.connectedAppStatus(), async () => [])),
  connectedAppRegister: (hostId: string, projectIds: number[]) => call<ConnectedAppStatus>("mcp_appconfig_register", { hostId, projectIds }, () => connectorRehearsal(() => connectorFixtureApi.connectedAppRegister(hostId, projectIds))),
  connectedAppRemove: (hostId: string) => call<ConnectedAppStatus>("mcp_appconfig_remove", { hostId }, () => connectorRehearsal(() => connectorFixtureApi.connectedAppRemove(hostId))),
  // The "key_save" kind is retired (31 Oct 2026: connected apps can no longer send a key; they
  // ask, and the person types it in Windows' key window). The backend closes any old one; this
  // guard only keeps one out of the generic approval form.
  agentRequestsPending: () => optionalCommand<AgentActionRequest[]>("agent_requests_pending", undefined, async () => [])
    .then((requests) => requests.filter((request) => request.kind !== "key_save")),
  agentRequestResolve: (requestId: number, approve: boolean, inputs: ResolveInputs) =>
    call<AgentActionRequest>("agent_request_resolve", { requestId, approve, inputs }),
  aiExplainPreview: (nodeId: number) =>
    optionalCommand<AiExplainPreview>("ai_explain_preview", { nodeId }, async () => ({ blocked: [], sendChars: 414, estTokens: 104, language: "Markdown" })),
  aiExplainFile: (nodeId: number, level: string, model: string) =>
    metered(optionalCommand<string>("ai_explain_file", { nodeId, level, model }, unavailable)),
  aiExplainText: (nodeId: number, snippet: string, level: string, model: string) =>
    metered(optionalCommand<string>("ai_explain_text", { nodeId, snippet, level, model }, unavailable)),
  aiReviewFile: (nodeId: number, level: string, model: string) =>
    metered(optionalCommand<string>("ai_review_file", { nodeId, level, model }, unavailable)),
  aiReviewText: (nodeId: number, snippet: string, level: string, model: string) =>
    metered(optionalCommand<string>("ai_review_text", { nodeId, snippet, level, model }, unavailable)),
  aiSendDisclosure: (nodeId: number, snippet: string | null, lens: string, level: string, model: string) =>
    optionalCommand<AiSendDisclosure>("ai_send_disclosure", { nodeId, snippet, lens, level, model }, async () => ({
      method: "POST",
      url: "http://127.0.0.1:11434/v1/chat/completions",
      requestBody: JSON.stringify({ model: model || browserFixtureProvider.model, stream: true, messages: [{ role: "user", content: "[gated local fixture content]" }] }, null, 2),
      fallbackRequestBody: JSON.stringify({ model: model || browserFixtureProvider.model, stream: false, messages: [{ role: "user", content: "[gated local fixture content]" }] }, null, 2),
      transport: "Streaming SSE, with one disclosed non-stream fallback",
      mode: "local",
      model: model || browserFixtureProvider.model,
      format: "chat_completions",
      sendChars: snippet?.length ?? 414,
      estTokens: Math.ceil((snippet?.length ?? 414) / 4)
    })),
  aiReadStream: async (nodeId: number, snippet: string | null, lens: string, level: string, model: string, approvedUrl: string, onDelta: (delta: string) => void) => {
    if (!hasTauriRuntime()) return unavailable();
    const onEvent = new Channel<string>();
    onEvent.onmessage = onDelta;
    return metered(optionalCommand<string>("ai_read_stream", { nodeId, snippet, lens, level, model, approvedUrl, onEvent }, unavailable));
  },
  aiWalkthroughPreview: (nodeId: number) =>
    optionalCommand<AiWalkthroughPreview>("ai_walkthrough_preview", { nodeId }, unavailable),
  aiWalkthroughFile: (nodeId: number, sectionIds: string[], level: string, model: string) =>
    metered(optionalCommand<string>("ai_walkthrough_file", { nodeId, sectionIds, level, model }, unavailable)),
  aiFollowUpPreview: (nodeId: number, sectionId: string, conversationId: string | null, question: string) =>
    optionalCommand<AiExplainPreview>("ai_follow_up_preview", { nodeId, sectionId, conversationId, question }, unavailable),
  aiFollowUp: (nodeId: number, sectionId: string, conversationId: string | null, question: string, level: string, model: string) =>
    metered(optionalCommand<AiFollowUpResult>("ai_follow_up", { nodeId, sectionId, conversationId, question, level, model }, unavailable)),
  aiGlossaryState: () => optionalCommand<AiGlossaryState>("ai_glossary_state", undefined, unavailable),
  setAiGlossaryEnabled: (enabled: boolean) =>
    optionalCommand<AiGlossaryState>("set_ai_glossary_enabled", { enabled }, unavailable),
  aiGlossaryRecord: (terms: string[]) =>
    optionalCommand<AiGlossaryState>("ai_glossary_record", { terms }, unavailable),
  aiAnnotationsForNode: (nodeId: number) =>
    optionalCommand<CodeAnnotation[]>("ai_annotations_for_node", { nodeId }, unavailable),
  aiAnnotationAdd: (nodeId: number, snippet: string, note: string) =>
    optionalCommand<CodeAnnotation>("ai_annotation_add", { nodeId, snippet, note }, unavailable),
  aiAnnotationDelete: (nodeId: number, annotationId: number) =>
    optionalCommand<boolean>("ai_annotation_delete", { nodeId, annotationId }, unavailable),
  aiChangeSetPreview: (projectId: number, sessionPaths: string[], sourceMode: RecapAiSourceMode, filePath?: string, editIndex?: number) =>
    optionalCommand<AiExplainPreview>("ai_change_set_preview", { projectId, sessionPaths, sourceMode, filePath, editIndex }, unavailable),
  aiNarrateSessionChanges: (projectId: number, sessionPaths: string[], sourceMode: RecapAiSourceMode, level: string, model: string) =>
    metered(optionalCommand<string>("ai_narrate_session_changes", { projectId, sessionPaths, sourceMode, level, model }, unavailable)),
  aiExplainChange: (projectId: number, sessionPaths: string[], sourceMode: RecapAiSourceMode, filePath: string, editIndex: number, level: string, model: string) =>
    metered(optionalCommand<string>("ai_explain_change", {
      request: { projectId, sessionPaths, sourceMode, filePath, editIndex, level, model }
    }, unavailable)),
  aiReviewChangeSet: (projectId: number, sessionPaths: string[], sourceMode: RecapAiSourceMode, level: string, model: string) =>
    metered(optionalCommand<string>("ai_review_change_set", { projectId, sessionPaths, sourceMode, level, model }, unavailable)),
  aiRewriteText: (nodeId: number, snippet: string, instruction: string, level: string, model: string) =>
    metered(optionalCommand<AiRewriteProposal>("ai_rewrite_text", { nodeId, snippet, instruction, level, model }, unavailable)),
  applyAiSuggestion: (proposalId: string) =>
    optionalCommand<AiSuggestionApplyResult>("apply_ai_suggestion", { proposalId }, unavailable),
  aiEditSessionsForNode: (nodeId: number, limit = 20) =>
    optionalCommand<AiEditSessionSummary[]>("ai_edit_sessions_for_node", { nodeId, limit }, unavailable),
  undoAiEditSession: (nodeId: number, sessionId: string) =>
    optionalCommand<EditSnapshotRestoreResult>("undo_ai_edit_session", { nodeId, sessionId }, unavailable),
  aiSummarizeProject: (projectId: number, level: string, model: string) =>
    metered(optionalCommand<AiProjectSummary>("ai_summarize_project", { projectId, level, model }, unavailable)),
  aiSummarizeProjectPreview: (projectId: number, level: string) =>
    optionalCommand<AiExplainPreview>("ai_summarize_project_preview", { projectId, level }, unavailable),
  aiSummarizeProjectDisclosure: (projectId: number, level: string, model: string) =>
    optionalCommand<AiSendDisclosure>("ai_summarize_project_disclosure", { projectId, level, model }, async () => ({
      method: "POST",
      url: "http://127.0.0.1:11434/v1/chat/completions",
      requestBody: JSON.stringify({ model: model || browserFixtureProvider.model, stream: false, messages: [{ role: "user", content: "[gated local project context]" }] }, null, 2),
      fallbackRequestBody: null,
      transport: "Complete response; no automatic retry.",
      mode: "local",
      model: model || browserFixtureProvider.model,
      format: "chat_completions",
      sendChars: 512,
      estTokens: 128
    })),
  /** Saves General AI's online-service key for the service at `address`; returns what to say. */
  aiKeySet: (key: string, address: string, replaceConfirmed = false) => optionalCommand<string>("ai_key_set", { key, address, replaceConfirmed }, async () => "Saved."),
  aiKeyStatus: () => optionalCommand<boolean>("ai_key_status", {}, async () => false),
  aiKeyClear: () => optionalCommand<void>("ai_key_clear", {}, async () => undefined),
  aiKeyUseForOnline: (shownHost: string) => optionalCommand<string>("ai_key_use_for_online", { shownHost }, unavailable),
  aiGeneralOptionsGet: () =>
    optionalCommand<GeneralAiOptionsView>("ai_general_options_get", {}, async () => ({
      active: browserFixtureProvider.mode,
      local: { baseUrl: browserFixtureProvider.baseUrl, model: browserFixtureProvider.model, format: browserFixtureProvider.format },
      online: { baseUrl: "", model: "", format: "" },
      codex: { baseUrl: "", model: "", format: "" },
      onlineHost: null,
      key: { saved: false, savedFor: null, forOnlineService: false }
    })),
  aiGeneralOptionUse: (mode: string) => optionalCommand<string>("ai_general_option_use", { mode }, unavailable),
  aiProviderGet: () =>
    optionalCommand<AiProviderConfig>("ai_provider_get", {}, async () => browserFixtureProvider),
  aiProviderSet: (mode: string, baseUrl: string, model: string, format: string) =>
    optionalCommand<void>("ai_provider_set", { mode, baseUrl, model, format }, async () => undefined),
  aiProviderTest: (mode: string, baseUrl: string, model: string, format: string) =>
    metered(optionalCommand<string>("ai_provider_test", { mode, baseUrl, model, format }, unavailable)),
  aiCodexCancel: () => optionalCommand<boolean>("ai_codex_cancel", {}, unavailable),
  aiProviderModels: (mode: string, baseUrl: string, model: string, format: string) =>
    optionalCommand<string[]>("ai_provider_models", { mode, baseUrl, model, format }, async () => [browserFixtureProvider.model]),
  aiLocalDiscover: () =>
    optionalCommand<AiLocalProviderCandidate[]>("ai_local_discover", undefined, async () => []),
  aiUsageStatus: (projectedInputTokens?: number, projectedOutputTokens?: number) =>
    optionalCommand<AiUsageStatus>("ai_usage_status", {
      projectedInputTokens: projectedInputTokens ?? null,
      projectedOutputTokens: projectedOutputTokens ?? null
    }, async () => browserFixtureUsage(projectedInputTokens, projectedOutputTokens)),
  aiUsageSetSoftCap: (softCapTokens: number | null) =>
    optionalCommand<AiUsageStatus>("ai_usage_set_soft_cap", { softCapTokens }, async () => ({ ...browserFixtureUsage(), softCapTokens })),
  aiUsageReset: () => optionalCommand<AiUsageStatus>("ai_usage_reset", undefined, async () => ({ ...browserFixtureUsage(), requestCount: 0, estimatedInputTokens: 0, estimatedOutputTokens: 0, estimatedTotalTokens: 0 }))
};
