import type { ConnectorAcceptanceScenario } from "./connectorAcceptance";
import type {
  AiKeyEntryItem, AiPrivateGrant, AiPurgeItem, AiPurgeOutcome, AiRequestSettings, AutomationActivityEntry, AutomationAgentSummary, AutomationCliPairing, AutomationCredential,
  AutomationReadGrant, AutomationStatus, ConnectedAppStatus
} from "./types";

/**
 * UI rehearsal only. No IPC, persistence, host configuration, actual credential,
 * listener or file access. Reloading the browser discards the entire scenario.
 * Native authentication, permissions and config-write correctness require their
 * own native acceptance; this small state machine does not emulate those gates.
 */
export function createConnectorFixtureApi(scenario: ConnectorAcceptanceScenario, knownProjectIds: number[]) {
  const hosts: ConnectedAppStatus[] = [
    { host: "claude", label: "Claude", configPath: "C:\\CodeHangar-QA-VIRTUAL\\.claude.json", configExists: true, readable: true, registered: false },
    { host: "cursor", label: "Cursor", configPath: "C:\\CodeHangar-QA-VIRTUAL\\.cursor\\mcp.json", configExists: true, readable: false, registered: false },
    { host: "codex", label: "ChatGPT", configPath: "C:\\CodeHangar-QA-VIRTUAL\\.codex\\config.toml", configExists: false, readable: true, registered: false }
  ];
  const agents: AutomationAgentSummary[] = [];
  const activity: AutomationActivityEntry[] = [];
  const failed = new Set<string>();
  const endpoint = "\\\\.\\pipe\\code-hangar-QA-NOT-A-REAL-ENDPOINT";
  let nextId = 1000;
  let comments = false;
  let fullControl = false;
  let readOnly = false;
  let aiSettings: AiRequestSettings = { backupFolder: null, recoveryFolder: null, moveDeleteInList: false };
  let privateGrants: AiPrivateGrant[] = [];
  let purgeQueue: AiPurgeItem[] = [];
  let purgeWithoutAsking = false;
  function maybeFail(command: string, type: "status-error" | "action-error") {
    if (scenario === type && !failed.has(command)) {
      failed.add(command);
      throw new Error(`QA rehearsal: ${command} failed once. Nothing changed. Try the same action again.`);
    }
  }
  function selectedProjects(projectIds: number[]) {
    if (projectIds.length === 0 || projectIds.some((id) => !knownProjectIds.includes(id))) {
      throw new Error("QA rehearsal requires explicitly selected fixture projects.");
    }
    return [...new Set(projectIds)];
  }
  function hostById(id: string) {
    const host = hosts.find((item) => item.host === id);
    if (!host || !host.readable) throw new Error("QA host configuration is unavailable; nothing changed.");
    return host;
  }
  function agentById(id: number) {
    const agent = agents.find((item) => item.id === id);
    if (!agent) throw new Error("QA local tool does not exist.");
    return agent;
  }
  function record(method: string, agent?: AutomationAgentSummary) {
    activity.unshift({ id: nextId++, agentId: agent?.id, agentName: agent?.name,
      method, status: "allowed", detail: "Simulated UI action only; no configuration or file was changed.",
      createdAt: new Date().toISOString() });
  }
  return {
    async connectedAppStatus(): Promise<ConnectedAppStatus[]> {
      maybeFail("connected-app status", "status-error");
      return structuredClone(hosts);
    },
    async connectedAppRegister(hostId: string, projectIds: number[]): Promise<ConnectedAppStatus> {
      selectedProjects(projectIds);
      const host = hostById(hostId);
      maybeFail("connect app", "action-error");
      host.registered = true;
      host.configExists = true;
      record("QA connect app");
      return { ...host };
    },
    async connectedAppRemove(hostId: string): Promise<ConnectedAppStatus> {
      const host = hostById(hostId);
      maybeFail("disconnect app", "action-error");
      host.registered = false;
      record("QA disconnect app");
      return { ...host };
    },
    async automationStatus(): Promise<AutomationStatus> {
      maybeFail("local-tool status", "status-error");
      return { enabled: true, endpoint, protocol: "QA-rehearsal", registeredAgents: agents.filter((agent) => agent.enabled).length,
        message: "In-memory QA rehearsal, not a running automation endpoint." };
    },
    async automationAgents(): Promise<AutomationAgentSummary[]> { return structuredClone(agents); },
    async automationActivity(limit: number): Promise<AutomationActivityEntry[]> { return structuredClone(activity.slice(0, limit)); },
    async automationRegister(name: string, scopes: string[], projectIds: number[]): Promise<AutomationCredential> {
      const projects = selectedProjects(projectIds);
      if (!name.trim() || scopes.length === 0) throw new Error("Choose a name and at least one capability.");
      maybeFail("register local tool", "action-error");
      const agent: AutomationAgentSummary = { id: nextId++, name: name.trim(), scopes: [...scopes], projectIds: projects,
        enabled: true, createdAt: new Date().toISOString(), lastSeenAt: null };
      agents.push(agent);
      record("QA register local tool", agent);
      return { agent: structuredClone(agent), token: `QA-NOT-A-CREDENTIAL-${agent.id}`, endpoint, protocol: "QA-rehearsal" };
    },
    async automationCliPair(profile: string, scopes: string[], projectIds: number[]): Promise<AutomationCliPairing> {
      const projects = selectedProjects(projectIds);
      if (!/^[a-z][a-z0-9-]{0,31}$/.test(profile) || profile.endsWith("-") || profile.includes("--")) {
        throw new Error("Use 1-32 lowercase letters, digits or single hyphens for the CLI profile.");
      }
      if (scopes.length === 0) throw new Error("Choose at least one capability.");
      const name = `Code Hangar CLI [${profile}]`;
      if (agents.some((agent) => agent.enabled && agent.name.toLocaleLowerCase() === name.toLocaleLowerCase())) {
        throw new Error(`The CLI profile \"${profile}\" is already paired.`);
      }
      maybeFail("pair CLI profile", "action-error");
      const agent: AutomationAgentSummary = {
        id: nextId++, name, scopes: [...scopes], projectIds: projects,
        enabled: true, createdAt: new Date().toISOString(), lastSeenAt: null
      };
      agents.push(agent);
      record("register_cli_profile", agent);
      return {
        agent: structuredClone(agent),
        profile,
        credentialAccount: `automation-cli/v1/${profile}`,
        protocol: "codehangar-agent/2"
      };
    },
    async automationRevoke(agentId: number): Promise<boolean> {
      const agent = agentById(agentId);
      maybeFail("revoke local tool", "action-error");
      agent.enabled = false;
      record("QA revoke local tool", agent);
      return true;
    },
    async automationForgetRevoked(agentId: number): Promise<boolean> {
      const agent = agentById(agentId);
      if (agent.enabled) throw new Error("Revoke the QA credential before removing its entry.");
      maybeFail("forget local tool", "action-error");
      agents.splice(agents.indexOf(agent), 1);
      return true;
    },
    async automationGrantRead(agentId: number, nodeId: number, minutes: number): Promise<AutomationReadGrant> {
      const agent = agentById(agentId);
      if (!agent.enabled) throw new Error("This QA credential is revoked.");
      maybeFail("temporary grant", "action-error");
      record("QA temporary grant (no file access)", agent);
      return { id: nextId++, agentId, nodeId, expiresAtMs: Date.now() + minutes * 60_000, revoked: false };
    },
    async commentWriteEnabled() { return comments; },
    async setCommentWriteEnabled(enabled: boolean) { comments = enabled; },
    async mcpFullControlEnabled() { return fullControl; },
    async setMcpFullControlEnabled(enabled: boolean) { fullControl = enabled; },
    async mcpReadOnlyMode() { return readOnly; },
    async setMcpReadOnlyMode(enabled: boolean) { readOnly = enabled; },
    async aiRequestSettings() { return { ...aiSettings }; },
    async aiKeyEntryQueue(): Promise<AiKeyEntryItem[]> { return []; },
    async aiKeyEntryPrompt(_requestId: number) { return "Saved."; },
    async aiPurgeQueue(): Promise<AiPurgeItem[]> { return purgeQueue.map((item) => ({ ...item })); },
    async aiPurgeSettle() {
      const before = purgeQueue.length;
      purgeQueue = purgeQueue.filter((item) => !item.gone);
      return before - purgeQueue.length;
    },
    async aiPurgeDeleteBackups(requestIds: number[]): Promise<AiPurgeOutcome> {
      const deleted = purgeQueue.filter((item) => item.kind === "backup" && requestIds.includes(item.requestId)).length;
      purgeQueue = purgeQueue.filter((item) => !(item.kind === "backup" && requestIds.includes(item.requestId)));
      return { deleted, closedRequests: deleted, problems: [] };
    },
    async aiPurgeWithoutAsking() { return purgeWithoutAsking; },
    async setAiPurgeWithoutAsking(enabled: boolean) { purgeWithoutAsking = enabled; return purgeWithoutAsking; },
    async aiPrivateGrants(): Promise<AiPrivateGrant[]> { return privateGrants.map((grant) => ({ ...grant })); },
    async aiPrivateGrantStop(grantId: number) {
      const before = privateGrants.length;
      privateGrants = privateGrants.filter((grant) => grant.id !== grantId);
      return privateGrants.length < before;
    },
    async setAiRequestFolder(setting: "backup_folder" | "recovery_folder", folder: string) {
      aiSettings = setting === "backup_folder" ? { ...aiSettings, backupFolder: folder } : { ...aiSettings, recoveryFolder: folder };
      return { ...aiSettings };
    },
    async setAiMoveDeleteInList(inList: boolean) {
      aiSettings = { ...aiSettings, moveDeleteInList: inList };
      return { ...aiSettings };
    }
  };
}
