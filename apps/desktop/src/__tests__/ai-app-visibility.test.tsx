// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";

import { aiAppLabel, aiAppShowNote, requestShowPreviousVersions, takeShowPreviousVersions } from "../aiAppShows";
import { runningTasksButtonText, runningTaskWaits } from "../RunningTasksButton";
import { runningTaskEntries, type RunningTaskActions, type RunningTaskSources } from "../runningTasks";
import type { AiAppActionRunning, AutomationActivityEntry, AutomationAgentSummary } from "../types";
import { automationActivityLabel, connectedAgentFor } from "../views/SettingsView";
import { AI_HIDDEN_NOTICES_HELP, AI_HIDDEN_NOTICES_LABEL, aiAppHistoryRow, AI_APP_ACTION_METHOD } from "../views/AiAppHistory";
import { AI_APP_BACKUP_STOP_HELP, AI_APP_FIND_STOP_HELP, AI_APP_WAIT_REASONS, describeRunningTask, stopRunningTask } from "../views/RunningTasksPanel";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const settings = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8") as string;

function sources(aiAppActions: AiAppActionRunning[]): RunningTaskSources {
  return {
    runningMutation: null,
    mutationBusy: false,
    mutationProgress: null,
    restoreAllProgress: null,
    finalRemove: { jobId: null, batchId: null, executionUnknown: false, finished: false, progress: null, reason: null },
    scans: [],
    deepScan: null,
    check: { running: false, jobId: null, status: null, targetLabel: null },
    aiTasks: [],
    aiRequestsWaiting: 0,
    startOverWaiting: false,
    aiAppActions
  };
}

function actions(overrides: Partial<RunningTaskActions> = {}): RunningTaskActions {
  return {
    stopMutation: vi.fn(),
    stopRestoreAll: vi.fn(),
    stopFinalRemove: vi.fn(),
    stopScan: vi.fn(),
    stopCheck: vi.fn(),
    showDeepScan: vi.fn(),
    stopDeepScan: vi.fn(),
    openRecovery: vi.fn(),
    openAiRequests: vi.fn(),
    cancelStartOver: vi.fn(),
    stopAiAppAction: vi.fn(),
    confirm: vi.fn(async () => true),
    ...overrides
  };
}

function running(id: number, extra: Partial<AiAppActionRunning> = {}): AiAppActionRunning {
  return { id, agentId: 7, appName: "Claude", action: "pin_item", description: "Pin an item for the person", startedAtMs: 1_000, stop: null, wait: "short", ...extra };
}

describe("an AI app's actions in the running-tasks list", () => {
  it("names the app and the action, with its elapsed time", () => {
    const input = sources([running(1)]);
    const entries = runningTaskEntries(input, [], []);
    expect(entries.map((entry) => entry.id)).toEqual(["ai-app:1"]);
    const view = describeRunningTask(entries[0], input, actions());
    expect(view.label).toBe("Claude (AI app): Pin an item for the person");
    expect(view.startedAt).toBe(1_000);
    expect(view.stop).toBeUndefined();
    expect(view.cannotStop).toBe(AI_APP_WAIT_REASONS.short);
    expect(runningTasksButtonText(entries, input)).toBe("1 running");
  });

  it("uses the Stop that kind of work has, and says why where there is none", async () => {
    const stop = vi.fn();
    const find = running(2, { action: "project_discovery_report", stop: "find_projects", wait: "" });
    const input = sources([find]);
    const view = describeRunningTask(runningTaskEntries(input, [], [])[0], input, actions({ stopAiAppAction: stop }));
    expect(view.stop?.help).toBe(AI_APP_FIND_STOP_HELP);
    await stopRunningTask(view, vi.fn(async () => true));
    expect(stop).toHaveBeenCalledWith(2);

    const backup = sources([running(3, { action: "mutation_backup_start", stop: "backup", wait: "" })]);
    const backupView = describeRunningTask(runningTaskEntries(backup, [], [])[0], backup, actions());
    expect(backupView.stop?.help).toBe(AI_APP_BACKUP_STOP_HELP);
    expect(backupView.stop?.ask).toBe(true);

    for (const wait of ["windows_question", "program", "ai_answer"] as const) {
      const input = sources([running(4, { wait })]);
      const entry = runningTaskEntries(input, [], [])[0];
      const view = describeRunningTask(entry, input, actions());
      expect(view.stop).toBeUndefined();
      expect(view.cannotStop).toBe(AI_APP_WAIT_REASONS[wait]);
      expect(runningTaskWaits(entry, input)).toBe(wait === "windows_question");
    }
  });

  it("is fed by the desktop's list and its event", () => {
    expect(app).toContain("\"ai-app-actions-changed\"");
    expect(app).toContain("aiAppActions\n  };");
    expect(app).toContain("stopAiAppAction:");
  });
});

describe("what an AI app showed the person", () => {
  it("says which app showed what", () => {
    expect(aiAppShowNote({ kind: "project", appName: "Claude", label: "Alpha" })).toBe("Claude (AI app) showed you the project Alpha.");
    expect(aiAppShowNote({ kind: "file", appName: "Codex", label: "README.md" })).toBe("Codex (AI app) showed you the file README.md.");
    expect(aiAppShowNote({ kind: "old_copies", appName: "Codex", label: "notes.md" })).toBe("Codex (AI app) showed you the old copies of notes.md.");
    expect(aiAppShowNote({ kind: "recovery", appName: "Cursor" })).toBe("Cursor (AI app) showed you Recovery.");
    expect(aiAppShowNote({ kind: "what_changed", label: "Alpha" })).toBe("An AI app showed you What changed in Alpha.");
    expect(aiAppShowNote({ kind: "conversation", appName: "Claude", label: "chat.jsonl" })).toBe("Claude (AI app) showed you the conversation chat.jsonl.");
  });

  it("unfolds a file's previous versions once, for that file only", () => {
    requestShowPreviousVersions(42);
    expect(takeShowPreviousVersions(41)).toBe(false);
    expect(takeShowPreviousVersions(42)).toBe(true);
    expect(takeShowPreviousVersions(42)).toBe(false);
  });

  it("is picked up from the desktop as the window opens", () => {
    expect(app).toContain("\"ai-app-show-available\"");
    expect(app).toContain("aiAppShowTake()");
    expect(app).toContain("showMoment({ tone: \"info\", title: aiAppShowNote(show)");
  });
});

describe("an AI app's own history", () => {
  const entry = (extra: Partial<AutomationActivityEntry>): AutomationActivityEntry => ({ id: 1, agentId: 7, agentName: "Claude", method: AI_APP_ACTION_METHOD, status: "allowed", detail: "Pin an item for the person", createdAt: "2026-11-05T10:00:00Z", ...extra });

  it("reads plainly: what, outcome and why not", () => {
    expect(aiAppHistoryRow(entry({}), () => "Other request")).toEqual({ what: "Pin an item for the person", outcome: "Done", reason: null });
    expect(aiAppHistoryRow(entry({ status: "denied", detail: "Pin an item for the person. Not done: That item isn't part of this project." }), () => "")).toEqual({
      what: "Pin an item for the person",
      outcome: "Not done",
      reason: "That item isn't part of this project."
    });
    expect(aiAppHistoryRow(entry({ method: "status", detail: "x" }), () => "Checked the connection")).toEqual({ what: "Checked the connection", outcome: "Allowed", reason: null });
  });

  it("opens from each app's row in Settings", () => {
    expect(settings).toContain("<AiAppHistory agentId={agent.id}");
    expect(settings).toContain(">History</button>");
  });

  // Live walk of 13 Nov 2026: an app connected with Connect had no History in its own card;
  // it was only inside "Set up another AI tool manually".
  // Live walk of 13 Nov 2026: most of a connected app's History read "Other request".
  it("names every request the backend logs in plain words", () => {
    const api = readFileSync(new URL("../../../../crates/hangar-api/src/lib.rs", import.meta.url), "utf8") as string;
    const body = api.slice(api.indexOf("fn automation_method_label("), api.indexOf("fn automation_result_detail("));
    const methods = [...body.matchAll(/=> "([a-z_]+)"/g)].map((match) => match[1]);
    expect(methods.length).toBeGreaterThan(30);
    for (const method of [...methods, "request_failed", "request_refused", "appconfig_rotate", "appconfig_register_rollback"]) {
      expect(automationActivityLabel(method), method).not.toBe("Other request");
    }
  });

  it("opens from a connected app's own card too, for that app's current access", () => {
    expect(settings).toContain("<AiAppHistory agentId={connectedAgentFor(appAgents, host.label)!.id}");
    const agent = (id: number, name: string, enabled: boolean) => ({ id, name, enabled, scopes: [], projectIds: [] }) as unknown as AutomationAgentSummary;
    const agents = [agent(1, "Claude", false), agent(2, "Cursor", true), agent(3, " claude ", true)];
    expect(connectedAgentFor(agents, "Claude")?.id).toBe(3);
    expect(connectedAgentFor(agents, "ChatGPT")).toBeUndefined();
  });
});

describe("an AI app's name in the window", () => {
  it("is always tagged, cleaned and capped, so no app passes for Code Hangar", () => {
    expect(aiAppLabel("Code Hangar")).toBe("Code Hangar (AI app)");
    expect(aiAppLabel("Cursor (AI app)")).toBe("Cursor (AI app)");
    const odd = ["Evil", 13, 10, 0x202e, "ppa", 0x200b, "  name"].map((part) => (typeof part === "number" ? String.fromCharCode(part) : part)).join("");
    expect(aiAppLabel(odd)).toBe("Evil ppa name (AI app)");
    expect(aiAppLabel("   ")).toBe("An AI app");
    expect(aiAppLabel(undefined)).toBe("An AI app");
    const long = aiAppLabel("x".repeat(200));
    expect(long.endsWith("… (AI app)")).toBe(true);
    expect(Array.from(long).length).toBeLessThanOrEqual(41 + " (AI app)".length);
  });
});

describe("notices while Code Hangar is hidden (owner rule, 6 Nov 2026)", () => {
  const history = readFileSync(new URL("../views/AiAppHistory.tsx", import.meta.url), "utf8") as string;

  it("has the person's switch in Settings › AI assistance, in the owner's words, on by default", async () => {
    expect(AI_HIDDEN_NOTICES_LABEL).toBe("Tell me when an AI app starts something while Code Hangar is hidden");
    expect(settings).toContain("<AiHiddenNoticesSwitch />");
    expect(AI_HIDDEN_NOTICES_HELP).toContain("never what is inside");
    expect(AI_HIDDEN_NOTICES_HELP).toContain("AI apps can't turn this off");
    const { connectorApi } = await import("../connectorApi");
    expect(await connectorApi.aiHiddenNoticesEnabled()).toBe(true);
    await connectorApi.setAiHiddenNoticesEnabled(false);
    expect(await connectorApi.aiHiddenNoticesEnabled()).toBe(false);
    await connectorApi.setAiHiddenNoticesEnabled(true);
    expect(await connectorApi.aiHiddenNoticesEnabled()).toBe(true);
  });

  it("can be turned off in one click from each app's History, and both places stay in step", () => {
    expect(history).toContain("<AiHiddenNoticesShortcut />");
    expect(history).toContain("Turn these notices off");
    expect(history).toContain("window.dispatchEvent(new Event(AI_HIDDEN_NOTICES_CHANGED_EVENT))");
    expect(history).toContain("window.addEventListener(AI_HIDDEN_NOTICES_CHANGED_EVENT, load)");
  });

  it("checks waiting requests at once when one brought the window up", () => {
    expect(app).toContain("[\"ai-requests-waiting\", requestsWaiting]");
    expect(app).toContain("const requestsWaiting = () => window.dispatchEvent(new Event(AI_REQUESTS_CHANGED_EVENT));");
  });
});
