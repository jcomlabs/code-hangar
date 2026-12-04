import { afterEach, describe, expect, it, vi } from "vitest";
import { browserConnectorAcceptanceScenario, connectorSettingsProjects } from "../connectorAcceptance";
import { createConnectorFixtureApi } from "../connectorFixtures";

afterEach(() => { vi.unstubAllGlobals(); vi.unstubAllEnvs(); });

describe("explicit browser Connector rehearsal boundary", () => {
  it("exposes demo project choices only to the explicit development browser rehearsal", () => {
    const projects = [{ id: 1, source: "fixture" }, { id: 2, source: "scan" }];
    vi.stubGlobal("window", { location: { search: "" } });
    expect(connectorSettingsProjects(projects)).toEqual([projects[1]]);
    vi.stubGlobal("window", { location: { search: "?acceptanceConnector=fixture" } });
    expect(connectorSettingsProjects(projects)).toEqual(projects);
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "?acceptanceConnector=fixture" } });
    expect(connectorSettingsProjects(projects)).toEqual([projects[1]]);
    vi.stubGlobal("window", { location: { search: "?acceptanceConnector=fixture" } });
    vi.stubEnv("DEV", false);
    expect(connectorSettingsProjects(projects)).toEqual([projects[1]]);
    vi.stubEnv("DEV", true);
    vi.stubEnv("MODE", "offline");
    expect(connectorSettingsProjects(projects)).toEqual([projects[1]]);
  });
  it("accepts only named scenarios in a development Connector browser", () => {
    vi.stubGlobal("window", { location: { search: "?acceptanceConnector=fixture" } });
    for (const scenario of ["fixture", "status-error", "action-error"]) {
      expect(browserConnectorAcceptanceScenario(`?acceptanceConnector=${scenario}`)).toBe(scenario);
    }
    expect(browserConnectorAcceptanceScenario("?acceptanceMutation=fixture")).toBeNull();
    expect(browserConnectorAcceptanceScenario("?acceptanceConnector=true")).toBeNull();
    expect(browserConnectorAcceptanceScenario("?acceptanceConnector=unknown")).toBeNull();
  });
  it("does not enable a capability in Tauri, production, Local or server rendering", () => {
    expect(browserConnectorAcceptanceScenario("?acceptanceConnector=fixture")).toBeNull();
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "?acceptanceConnector=fixture" } });
    expect(browserConnectorAcceptanceScenario()).toBeNull();
    vi.stubGlobal("window", { location: { search: "?acceptanceConnector=fixture" } });
    vi.stubEnv("DEV", false);
    expect(browserConnectorAcceptanceScenario()).toBeNull();
    vi.stubEnv("DEV", true);
    vi.stubEnv("MODE", "offline");
    expect(browserConnectorAcceptanceScenario()).toBeNull();
  });
});

describe("isolated Connector UI scenarios (not native permission/configuration acceptance)", () => {
  it("covers existing, absent and unreadable host configs without changing unreadable data", async () => {
    const api = createConnectorFixtureApi("fixture", [1, 2]);
    const before = await api.connectedAppStatus();
    expect(before.map((host) => [host.configExists, host.readable])).toEqual([[true, true], [true, false], [false, true]]);
    await expect(api.connectedAppRegister("cursor", [1])).rejects.toThrow("unavailable");
    await expect(api.connectedAppRegister("claude", [])).rejects.toThrow("explicitly selected");
    await expect(api.connectedAppRegister("claude", [999])).rejects.toThrow("explicitly selected");
    expect(await api.connectedAppStatus()).toEqual(before);
    expect((await api.connectedAppRegister("codex", [2])).registered).toBe(true);
    expect((await api.connectedAppRemove("codex")).registered).toBe(false);
  });
  it("keeps registration failures unchanged and supports the same deliberate retry", async () => {
    const api = createConnectorFixtureApi("action-error", [1]);
    await expect(api.connectedAppRegister("claude", [1])).rejects.toThrow("failed once");
    expect((await api.connectedAppStatus())[0].registered).toBe(false);
    expect((await api.connectedAppRegister("claude", [1])).registered).toBe(true);
    await expect(api.connectedAppRemove("claude")).rejects.toThrow("failed once");
    expect((await api.connectedAppStatus())[0].registered).toBe(true);
    expect((await api.connectedAppRemove("claude")).registered).toBe(false);
  });
  it("lets both initial status checks fail independently once and recover", async () => {
    const api = createConnectorFixtureApi("status-error", [1]);
    await expect(api.connectedAppStatus()).rejects.toThrow("connected-app status");
    await expect(api.automationStatus()).rejects.toThrow("local-tool status");
    expect(await api.connectedAppStatus()).toHaveLength(3);
    expect((await api.automationStatus()).enabled).toBe(true);
  });
  it("rehearses token display, active/revoked/forgotten entries and retained body-free activity", async () => {
    const api = createConnectorFixtureApi("fixture", [1, 2]);
    const credential = await api.automationRegister(" QA helper ", ["read_structure"], [2]);
    expect(credential.token).toMatch(/^QA-NOT-A-CREDENTIAL-/);
    expect(credential.agent).toMatchObject({ name: "QA helper", scopes: ["read_structure"], projectIds: [2], enabled: true });
    expect((await api.automationStatus()).registeredAgents).toBe(1);
    await expect(api.automationForgetRevoked(credential.agent.id)).rejects.toThrow("Revoke");
    await api.automationGrantRead(credential.agent.id, 7, 10);
    await api.automationRevoke(credential.agent.id);
    await expect(api.automationGrantRead(credential.agent.id, 7, 10)).rejects.toThrow("revoked");
    expect((await api.automationStatus()).registeredAgents).toBe(0);
    await api.automationForgetRevoked(credential.agent.id);
    expect(await api.automationAgents()).toEqual([]);
    expect(await api.automationActivity(100)).toHaveLength(3);
    expect(JSON.stringify(await api.automationActivity(100))).not.toContain(credential.token);
  });
  it("pairs a CLI profile without returning a token and refuses a duplicate", async () => {
    const api = createConnectorFixtureApi("fixture", [1, 2]);
    const pairing = await api.automationCliPair(
      "default",
      ["read_structure", "read_graph", "build_plan", "execute_plan"],
      [2]
    );
    expect(pairing).toMatchObject({
      profile: "default",
      credentialAccount: "automation-cli/v1/default",
      protocol: "codehangar-agent/2",
      agent: {
        name: "Code Hangar CLI [default]",
        projectIds: [2],
        enabled: true
      }
    });
    expect(JSON.stringify(pairing)).not.toMatch(/token|accessKey|secret/i);
    await expect(api.automationCliPair("default", ["read_structure"], [2])).rejects.toThrow("already paired");
    await api.automationRevoke(pairing.agent.id);
    const repaired = await api.automationCliPair("default", ["read_structure"], [1]);
    expect(repaired.agent.id).not.toBe(pairing.agent.id);
    expect(repaired.agent.projectIds).toEqual([1]);
  });
  it("supports manual-action failures and retries without duplicate registrations", async () => {
    const api = createConnectorFixtureApi("action-error", [1]);
    await expect(api.automationRegister("QA", ["read_structure"], [1])).rejects.toThrow("failed once");
    expect(await api.automationAgents()).toHaveLength(0);
    const { agent } = await api.automationRegister("QA", ["read_structure"], [1]);
    await expect(api.automationRevoke(agent.id)).rejects.toThrow("failed once");
    expect((await api.automationAgents())[0].enabled).toBe(true);
    await api.automationRevoke(agent.id);
    await expect(api.automationForgetRevoked(agent.id)).rejects.toThrow("failed once");
    expect(await api.automationAgents()).toHaveLength(1);
    await api.automationForgetRevoked(agent.id);
    expect(await api.automationAgents()).toHaveLength(0);
  });
  it("keeps returned records and toggles isolated to one rehearsal", async () => {
    const api = createConnectorFixtureApi("fixture", [1]);
    const other = createConnectorFixtureApi("fixture", [1]);
    (await api.connectedAppStatus())[0].registered = true;
    expect((await api.connectedAppStatus())[0].registered).toBe(false);
    const credential = await api.automationRegister("QA", ["read_structure"], [1]);
    credential.agent.projectIds.push(9);
    expect((await api.automationAgents())[0].projectIds).toEqual([1]);
    await api.setCommentWriteEnabled(true);
    await api.setMcpFullControlEnabled(true);
    await api.setMcpReadOnlyMode(true);
    expect(await api.commentWriteEnabled()).toBe(true);
    expect(await other.commentWriteEnabled()).toBe(false);
    expect(await other.mcpFullControlEnabled()).toBe(false);
    expect(await other.mcpReadOnlyMode()).toBe(false);
    expect(await other.automationAgents()).toEqual([]);
  });
});
