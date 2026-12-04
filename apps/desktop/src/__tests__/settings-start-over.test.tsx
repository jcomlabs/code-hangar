// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import { fixtureApi } from "../fixtures";
import { scanStatusIsActive } from "../scanStatusStore";
import * as backendMessage from "../backendMessage";
import {
  START_OVER_NOTICE_STORAGE_KEY,
  rememberStartOverNotice,
  startOverMoment,
  startOverWelcome,
  startOverNoticeCopy,
  takeStartOverNotice
} from "../settingsActions";
import {
  SettingsFoldersView,
  SettingsGlossaryCard,
  SettingsProtectionView,
  protectedZoneLevelLabel,
  protectedZoneRuleLabel,
  scanPhaseLabel
} from "../views/SettingsView";
import { START_OVER_ERASE_RECOVERY_ERASES, START_OVER_KEEP_RECOVERY_KEEPS, StartOverDialog, startOverSummary } from "../views/StartOverDialog";
import type { ProtectedZone, ScanRoot, ScanStatus } from "../types";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const apiSource = readFileSync(new URL("../api.ts", import.meta.url), "utf8") as string;

// The same phrases base-ai-cleanliness keeps out of the Local edition, plus the
// case-sensitive markers scripts/check-frontend-edition.mjs forbids in the Local bundle.
const LOCAL_FORBIDDEN = ["AI Assist", "connected AI apps", "Review AI summary request", "AI provider", "AI Connector", "Explain with AI", "Jev"];

function appCallback<T>(name: string, nextName: string, bindings: Record<string, unknown>): T {
  const start = app.indexOf(`const ${name} = useCallback`);
  const end = app.indexOf(`const ${nextName} = useCallback`, start);
  if (start < 0 || end < 0) throw new Error(`Missing callback boundary for ${name}`);
  const { outputText } = ts.transpileModule(app.slice(start, end), {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext }
  });
  // App callbacks put backend errors into plain words with the real presenter.
  const scope: Record<string, unknown> = {
    ...backendMessage,
    setFoldersActionError: () => undefined,
    ...bindings
  };
  const create = new Function(...Object.keys(scope), "useCallback", `${outputText}\nreturn ${name};`);
  return create(...Object.values(scope), (callback: unknown) => callback) as T;
}

describe("Stop scan in Project folders", () => {
  function controls(state = "completed") {
    const snapshot = { state, rootIds: [7], message: state };
    const bindings = {
      api: { scanCancel: vi.fn(async () => undefined), scanStatus: vi.fn(async () => snapshot) },
      setStatusText: vi.fn(), setScanStatus: vi.fn(), refreshAfterScanFinish: vi.fn(),
      scanStatusIsActive, cancelScanRef: { current: undefined }
    };
    const stop = appCallback<(job: string) => Promise<void>>("cancelScan", "removeOrphanProject", bindings);
    return { ...bindings, stop, snapshot };
  }

  it.each(["completed", "partial", "cancelled", "failed"])("refreshes the inventory from the final %s result", async (state) => {
    const task = controls(state);
    await task.stop("scan-1");
    expect(task.setScanStatus).toHaveBeenCalledWith(task.snapshot);
    expect(task.setStatusText).toHaveBeenCalledWith(state);
    expect(task.refreshAfterScanFinish).toHaveBeenCalledOnce();
  });

  it("keeps showing the running task until the worker stops", async () => {
    const task = controls("cancelling");
    await task.stop("scan-1");
    expect(task.setScanStatus).toHaveBeenCalledWith(task.snapshot);
    expect(task.refreshAfterScanFinish).not.toHaveBeenCalled();
  });

  it("distinguishes a failed status read from a rejected stop request", async () => {
    const task = controls();
    task.api.scanStatus.mockRejectedValueOnce(new Error("Progress unavailable"));
    await task.stop("scan-1");
    expect(task.setStatusText).toHaveBeenCalledWith(expect.stringContaining("Stop requested."));
    expect(task.refreshAfterScanFinish).not.toHaveBeenCalled();
    task.api.scanCancel.mockRejectedValueOnce(new Error("Request unavailable"));
    await task.stop("scan-1");
    expect(task.api.scanStatus).toHaveBeenCalledTimes(1);
    expect(task.setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("stop the scan"));
  });
});

function controlsHaveHoverHelp(html: string) {
  const controls = html.match(/<(button|input|select|summary)\b[^>]*>/g) ?? [];
  expect(controls.length).toBeGreaterThan(0);
  for (const tag of controls) {
    // A control inside a labelled row inherits the row's help (toggle-row / choice labels).
    if (/<input\b/.test(tag) && !/data-help=/.test(tag)) continue;
    const help = /data-help="([^"]*)"/.exec(tag)?.[1] ?? "";
    expect(help.length, tag).toBeGreaterThanOrEqual(20);
  }
}

class MemoryStorage {
  values = new Map<string, string>();
  getItem(key: string) { return this.values.get(key) ?? null; }
  setItem(key: string, value: string) { this.values.set(key, value); }
  removeItem(key: string) { this.values.delete(key); }
}

describe("Start over: what each choice erases and keeps", () => {
  it("lists the same erased and kept items for both choices, without AI lines in Local", () => {
    const local = startOverSummary({ connectorBuild: false, projectCount: 3, rootCount: 2 });
    expect(local.erased[0]).toBe("Your list of 3 projects (2 project folders)");
    expect(local.erased).toContain("Your notes and comments");
    // Saved reviews (the change ledger) live in the data file too, so they go either way.
    expect(local.erased).toContain("Review marks and the changes saved with them (Saved from earlier reviews)");
    expect(local.erased.join(" ")).toContain("Saved from earlier reviews");
    expect(local.erased).toContain("Recent and pinned items");
    expect(local.erased).toContain("Recent file changes it noticed in your projects");
    expect(local.erased.some((line) => line.startsWith("Project test commands you approved"))).toBe(true);
    expect(local.erased).not.toContain("Your personal glossary");
    // Previous versions follow the Recovery choice , so they are never listed as "either way".
    expect([...local.erased, ...local.kept].some((line) => line.includes("Previous versions"))).toBe(false);
    expect(local.keepRecoveryKeeps.some((line) => line.startsWith("Previous versions of files you edited"))).toBe(true);
    expect(local.eraseRecoveryErases.some((line) => line.startsWith("Previous versions of files you edited") && line.includes("saved copies"))).toBe(true);
    // So do the backups of AI app project lists.
    expect(local.kept.join(" ")).not.toContain("AI app project lists");
    expect(local.keepRecoveryKeeps.join(" ")).toContain("AI app project lists");
    expect(local.eraseRecoveryErases.join(" ")).toContain("AI app project lists");
    // Erase says where moved files stay and never promises a restore it can't do.
    expect(local.eraseRecoveryErases[0]).toContain("Files already in recovery folders stay on your drive");
    expect(local.eraseRecoveryErases.join(" ")).not.toMatch(/can still be restored|stay restorable|show again/);
    expect(local.keepRecoveryKeeps[0]).toContain("stay restorable");
    expect(local.kept).toContain("Your project folders and every file in them");
    expect(local.kept).toContain("Files in the recovery and backup folders you chose on your drives");
    // One glossary term for where Code Hangar keeps its own things.
    expect([...local.keepRecoveryKeeps, ...local.eraseRecoveryErases, ...local.kept].join(" ")).not.toContain("data folder");
    expect(local.eraseRecoveryErases.join(" ")).toContain("next to Code Hangar's data file");
    for (const phrase of LOCAL_FORBIDDEN) {
      expect([...local.erased, ...local.kept].join(" ")).not.toContain(phrase);
    }
  });

  it("names the Connector settings that are erased and the keys that stay in Windows", () => {
    const connector = startOverSummary({ connectorBuild: true, projectCount: 1, rootCount: 1 });
    expect(connector.erased[0]).toBe("Your list of 1 project (1 project folder)");
    expect(connector.erased).toContain("Explain with AI and Second opinion settings");
    expect(connector.erased).toContain("Your personal glossary");
    expect(connector.erased.join(" ")).toContain("Connected apps stop working until you connect them again");
    expect(connector.kept.join(" ")).toContain("API keys saved in Windows Credential Manager");
    expect(connector.erased.join(" ")).not.toContain("connected AI apps");
  });

  it("defaults to Keep Recovery and keeps Erase and restart off until the box is ticked", () => {
    const html = renderToStaticMarkup(createElement(StartOverDialog, {
      connectorBuild: false,
      projectCount: 4,
      rootCount: 4,
      onCancel: () => undefined,
      onConfirm: () => undefined
    }));
    controlsHaveHoverHelp(html);
    expect(html).toContain("Start over?");
    expect(html).toContain("Keep Recovery");
    expect(html).toContain("Erase Recovery too");
    // Each choice lists exactly what it keeps or also erases.
    expect(html).toContain("Keeps:");
    expect(html).toContain("Also erases:");
    for (const line of [...START_OVER_KEEP_RECOVERY_KEEPS, ...START_OVER_ERASE_RECOVERY_ERASES]) {
      expect(html).toContain(line.replaceAll("'", "&#x27;"));
    }
    expect(html.match(/role="listitem"/g)).toHaveLength(START_OVER_KEEP_RECOVERY_KEEPS.length + START_OVER_ERASE_RECOVERY_ERASES.length);
    expect(html).toContain("Erased either way");
    expect(html).toContain("Kept either way");
    // Keep Recovery is the checked radio.
    expect(html).toMatch(/type="radio" name="start-over-recovery" checked=""/);
    expect(html.match(/type="radio"/g)).toHaveLength(2);
    // The destructive button starts disabled and names its result.
    expect(html).toMatch(/<button type="button" class="danger-button" disabled=""[^>]*>Erase and restart<\/button>/);
    expect(html).not.toMatch(/Reset all|unregister|inventory|Deep Scan|reclaim/i);
    for (const phrase of LOCAL_FORBIDDEN) expect(html).not.toContain(phrase);
  });

  it("is the dialog App mounts, with the choice passed straight to the reset call", () => {
    expect(app).toContain("<StartOverDialog\n          connectorBuild={connectorFrontendBuild}");
    expect(app).toContain("void resetAllProjects(choice);");
    expect(app).not.toContain("function ResetAllDialog(");
  });
});

describe("Start over: the frontend side of the keep/erase contract", () => {
  it("sends keepRecovery to reset_all_projects", () => {
    expect(apiSource).toContain('call<number>("reset_all_projects", { keepRecovery: options.keepRecovery }, () => fixtureApi.resetAllProjects(options))');
  });

  it("accepts the same choice in the browser fixture", async () => {
    await expect(fixtureApi.resetAllProjects({ keepRecovery: false })).resolves.toEqual(expect.any(Number));
    await expect(fixtureApi.resetAllProjects({ keepRecovery: true })).resolves.toEqual(expect.any(Number));
  });

  function resetBindings() {
    const noop = () => undefined;
    return {
      blockCatalogRemovalForDrafts: vi.fn(() => false),
      setStatusText: vi.fn(),
      planJobId: null as string | null,
      mutationBusy: false,
      resettingRef: { current: false },
      selectionSeq: { current: 0 },
      beginProject: vi.fn(),
      previewCacheRef: { current: new Map() },
      manualPreviewClearProjectRef: { current: null },
      setSelectedProjectId: noop,
      setPreview: noop,
      setPreviewSession: noop,
      setSessionPreview: noop,
      setSessionPreviewError: noop,
      setTabs: noop,
      setBackStack: noop,
      setForwardStack: noop,
      setFolderExplanation: noop,
      setRelationships: noop,
      setProjectDiscoveryReport: noop,
      setSessionInventory: noop,
      setSessionInventoryState: noop,
      setSessionInventoryRefreshing: noop,
      setSessionInventoryError: noop,
      setPlanTargetNode: noop,
      setOperationPlan: noop,
      setRiskReport: noop,
      setRoots: vi.fn(),
      setProjects: vi.fn(),
      setProjectsFromCache: noop,
      loadProjectsLite: vi.fn(),
      rememberStartOverNotice: vi.fn(),
      api: {
        operationPlanCancel: vi.fn(async (_jobId: string) => undefined),
        operationPlanStatus: vi.fn(async (_jobId: string) => ({ state: "cancelled" })),
        cacheDiscoverySnapshot: vi.fn(async () => undefined),
        resetAllProjects: vi.fn(async (_options: { keepRecovery: boolean }) => 2),
        restartApp: vi.fn(async () => undefined)
      }
    };
  }

  it.each([true, false])("passes keepRecovery=%s through, remembers the choice, then restarts", async (keepRecovery) => {
    const bindings = resetBindings();
    await appCallback<(choice: { keepRecovery: boolean }) => Promise<void>>("resetAllProjects", "cancelScan", bindings)({ keepRecovery });
    expect(bindings.api.resetAllProjects).toHaveBeenCalledWith({ keepRecovery });
    expect(bindings.rememberStartOverNotice).toHaveBeenCalledWith(keepRecovery ? "kept-recovery" : "erased-recovery");
    expect(bindings.api.restartApp).toHaveBeenCalledOnce();
    expect(bindings.setStatusText).toHaveBeenLastCalledWith("Code Hangar forgot 2 projects. Restarting now…");
  });

  it("says nothing was started over when the backend refuses, and does not restart", async () => {
    const bindings = resetBindings();
    bindings.api.resetAllProjects.mockRejectedValue(new Error("Cancel the active scan first."));
    await appCallback<(choice: { keepRecovery: boolean }) => Promise<void>>("resetAllProjects", "cancelScan", bindings)({ keepRecovery: true });
    expect(bindings.api.restartApp).not.toHaveBeenCalled();
    expect(bindings.rememberStartOverNotice).not.toHaveBeenCalled();
    expect(bindings.setStatusText).toHaveBeenLastCalledWith("Code Hangar didn't start over: Cancel the active scan first. Your projects stay in the list.");
    // Nothing on screen is cleared before the backend accepts, so a refusal
    // leaves the folders, projects and selection exactly as they were.
    expect(bindings.setRoots).not.toHaveBeenCalled();
    expect(bindings.setProjects).not.toHaveBeenCalled();
    expect(bindings.beginProject).not.toHaveBeenCalled();
    expect(bindings.api.cacheDiscoverySnapshot).not.toHaveBeenCalled();
    expect(bindings.resettingRef.current).toBe(false);
  });

  it("keeps the backend's own next step when its refusal is a whole sentence", async () => {
    const bindings = resetBindings();
    bindings.api.resetAllProjects.mockRejectedValue(new Error("Code Hangar didn't start over again because a start over is already waiting. Nothing changed. Restart Code Hangar to finish it, or press Cancel start over in Settings › Project folders."));
    await appCallback<(choice: { keepRecovery: boolean }) => Promise<void>>("resetAllProjects", "cancelScan", bindings)({ keepRecovery: true });
    const last = String(bindings.setStatusText.mock.calls.at(-1)?.[0]);
    expect(last).toContain("Code Hangar didn't start over again because a start over is already waiting.");
    expect(last).toContain("Cancel start over in Settings › Project folders");
    expect(last).not.toContain("didn't start over: Code Hangar");
    expect(bindings.setRoots).not.toHaveBeenCalled();
  });

  it("waits for a backup, move or restore instead of starting over", async () => {
    const bindings = resetBindings();
    bindings.mutationBusy = true;
    await appCallback<(choice: { keepRecovery: boolean }) => Promise<void>>("resetAllProjects", "cancelScan", bindings)({ keepRecovery: true });
    expect(bindings.api.resetAllProjects).not.toHaveBeenCalled();
    expect(bindings.setRoots).not.toHaveBeenCalled();
    expect(bindings.setStatusText).toHaveBeenLastCalledWith("Code Hangar didn't start over because a backup, move or restore is still running. Nothing changed. Wait for it to finish, then start over. The running tasks button at the top of the window shows what is running and stops what is safe to stop.");
  });

  it("stops a running cleanup check and waits until it has stopped before asking the backend", async () => {
    const bindings = resetBindings();
    bindings.planJobId = "plan-7";
    const order: string[] = [];
    bindings.api.operationPlanCancel.mockImplementation(async () => { order.push("cancel"); });
    bindings.api.operationPlanStatus.mockImplementation(async () => { order.push("status"); return { state: "cancelled" }; });
    bindings.api.resetAllProjects.mockImplementation(async () => { order.push("reset"); return 2; });
    await appCallback<(choice: { keepRecovery: boolean }) => Promise<void>>("resetAllProjects", "cancelScan", bindings)({ keepRecovery: false });
    expect(order).toEqual(["cancel", "status", "reset"]);
    expect(bindings.api.operationPlanCancel).toHaveBeenCalledWith("plan-7");
    expect(bindings.api.restartApp).toHaveBeenCalledOnce();
  });

  it("tells the person to reopen when the wipe is scheduled but the restart fails", async () => {
    const bindings = resetBindings();
    bindings.api.restartApp.mockRejectedValue(new Error("spawn failed"));
    await appCallback<(choice: { keepRecovery: boolean }) => Promise<void>>("resetAllProjects", "cancelScan", bindings)({ keepRecovery: false });
    expect(bindings.rememberStartOverNotice).toHaveBeenCalledWith("erased-recovery");
    const last = String(bindings.setStatusText.mock.calls.at(-1)?.[0]);
    expect(last).toContain("Close and reopen it to finish starting over.");
    expect(last).not.toContain("didn't start over");
  });

  it("offers Add projects once on the first launch after the restart", () => {
    const storage = new MemoryStorage();
    rememberStartOverNotice("kept-recovery", storage as unknown as Storage);
    expect(storage.getItem(START_OVER_NOTICE_STORAGE_KEY)).toBe("kept-recovery");
    expect(takeStartOverNotice(storage as unknown as Storage)).toBe("kept-recovery");
    expect(takeStartOverNotice(storage as unknown as Storage)).toBeNull();
    storage.setItem(START_OVER_NOTICE_STORAGE_KEY, "something-else");
    expect(takeStartOverNotice(storage as unknown as Storage)).toBeNull();
    const throwing = { getItem: () => { throw new Error("blocked"); }, setItem: () => { throw new Error("blocked"); }, removeItem: () => undefined };
    expect(() => rememberStartOverNotice("erased-recovery", throwing as unknown as Storage)).not.toThrow();
    expect(takeStartOverNotice(throwing as unknown as Storage)).toBeNull();

    expect(app).toContain("const remembered = takeStartOverNotice();");
    expect(app).toContain("const moment = startOverMoment(backendNotice, remembered);");
    expect(app).toContain('? { label: "Add projects", run: () => setAddProjectsVisible(true) }');
    expect(app).toContain('? { label: "Open Recovery", run: () => showRecovery() }');
  });

  it("prefers the backend's report of what really happened at this launch", () => {
    const kept = startOverMoment({ code: "start_over_recovery_kept", tone: "info", title: "Code Hangar started over and kept Recovery", detail: "Files in recovery folders can still be restored from Recovery." }, "erased-recovery");
    expect(kept).toEqual({ tone: "success", title: "Code Hangar started over and kept Recovery", detail: "Files in recovery folders can still be restored from Recovery.", next: "add-projects" });
    // Recovery not back yet is an attention outcome that leads to Recovery, never to a success claim.
    const notBack = startOverMoment({ code: "start_over_recovery_not_restored", tone: "attention", title: "Recovery isn't back yet", detail: "Code Hangar tries again each time it starts." }, "kept-recovery");
    expect(notBack?.tone).toBe("attention");
    expect(notBack?.next).toBe("recovery");
    expect(startOverMoment({ code: "start_over_not_done", tone: "attention", title: "Start over didn't happen", detail: "Nothing was erased." }, null)?.next).toBe("project-folders");
    // Still waiting: Project folders is where the person can restart or cancel the start over.
    const waiting = startOverMoment({ code: "start_over_waiting", tone: "attention", title: "Start over hasn't happened yet", detail: "Restart Code Hangar." }, "kept-recovery");
    expect(waiting?.next).toBe("project-folders");
    expect(waiting?.tone).toBe("attention");
    expect(startOverMoment({ code: "start_over_done", tone: "info", title: "Code Hangar started over", detail: "Erased." }, null)?.next).toBe("add-projects");
    // Other startup notices are not this flow's to show; without a remembered choice nothing appears.
    expect(startOverMoment({ code: "something_else", tone: "info", title: "x", detail: "y" }, null)).toBeNull();
    expect(startOverMoment(null, null)).toBeNull();
    expect(startOverMoment(null, "kept-recovery")?.next).toBe("project-folders");
  });

  it.each(["kept-recovery", "erased-recovery"] as const)("uses the real startup callback with confirmed, refused, empty and unavailable reports for %s", async (choice) => {
    const start = app.indexOf("const remembered = takeStartOverNotice();");
    const end = app.indexOf("// showRecovery and showSettings", start);
    expect(start).toBeGreaterThan(0);
    expect(end).toBeGreaterThan(start);
    const callback = app.slice(start, end).replace("void api.startupStatus()", "return api.startupStatus()");
    const done = { code: "start_over_done", tone: "info", title: "Confirmed restart", detail: "Confirmed by the backend." };
    const waiting = { code: "start_over_recovery_not_restored", tone: "attention", title: "Recovery isn't back yet", detail: "Check Recovery." };
    for (const status of [done, waiting, null, undefined]) {
      const startupStatus = status === undefined ? vi.fn().mockRejectedValue(new Error("unavailable")) : vi.fn().mockResolvedValue({ notice: status });
      const showMoment = vi.fn();
      const setStartOverWelcomeNotice = vi.fn();
      const bindings = { api: { startupStatus }, startOverMoment, startOverWelcome, takeStartOverNotice: () => choice,
        showMoment, setStartOverWelcomeNotice, setStatusText: vi.fn(), shellOpenHasPriorityRef: { current: false } };
      await new Function(...Object.keys(bindings), callback)(...Object.values(bindings));
      expect(startupStatus).toHaveBeenCalledOnce();
      if (status === done) {
        expect(setStartOverWelcomeNotice).toHaveBeenCalledWith({ title: done.title, detail: done.detail });
        expect(showMoment).not.toHaveBeenCalled();
      } else {
        expect(setStartOverWelcomeNotice).not.toHaveBeenCalled();
        expect(showMoment).toHaveBeenCalledWith(expect.objectContaining({
          tone: "attention", title: status === waiting ? waiting.title : "Start over is unconfirmed",
          detail: status === waiting ? waiting.detail : expect.stringContaining(status === undefined ? "couldn't read the startup result" : "no startup result")
        }));
      }
    }
  });

  it("describes either remembered choice without claiming that the reset or Recovery change succeeded", () => {
    const kept = startOverNoticeCopy("kept-recovery");
    const erased = startOverNoticeCopy("erased-recovery");
    expect(kept.detail).toContain("asked to keep Recovery");
    expect(erased.detail).toContain("asked to erase Recovery");
    for (const copy of [kept, erased]) {
      expect(copy.title).toBe("Start over is unconfirmed");
      expect(copy.detail).not.toMatch(/started over|Recovery was erased|you kept Recovery/);
    }
  });
});

const roots: ScanRoot[] = [
  { id: 1, path: "C:\\Work\\Alpha", enabled: true },
  { id: 2, path: "C:\\Work\\Beta", enabled: false }
];

const runningStatus: ScanStatus = {
  jobId: "job-1",
  state: "running",
  scanPhase: "scanning",
  scannedFiles: 40,
  indexedDocuments: 3,
  startedAtMs: Date.now() - 4_000,
  updatedAtMs: Date.now(),
  lastProgressAtMs: Date.now(),
  estimatedTotalFiles: 100,
  partial: false,
  rootIds: [1],
  rootPaths: ["C:\\Work\\Alpha"],
  message: "Scanning C:\\Work\\Alpha"
};

function foldersHtml(overrides: Partial<Parameters<typeof SettingsFoldersView>[0]> = {}) {
  return renderToStaticMarkup(createElement(SettingsFoldersView, {
    roots,
    rootIsScanning: (rootId: number) => rootId === 1,
    startRootScan: () => undefined,
    toggleRoot: () => undefined,
    unregisterRoot: () => undefined,
    latestScanStatus: runningStatus,
    scanStatusList: [runningStatus],
    cancelScan: () => undefined,
    onCompactDatabase: () => undefined,
    compactBusy: false,
    onResetAll: () => undefined,
    onAddProjects: () => undefined,
    onRefreshProjects: () => undefined,
    ...overrides
  }));
}

describe("Project folders page", () => {
  it("keeps Start over closed while a backup, move or restore runs, and says why", () => {
    const reason = "Wait for the backup, move or restore to finish, then start over.";
    const html = foldersHtml({ rootIsScanning: () => false, startOverBlockedReason: reason });
    const button = html.match(/<button[^>]*>Start over…<\/button>/)?.[0] ?? "";
    expect(button).toContain('disabled=""');
    expect(button).toContain(`data-help="${reason}"`);
    const open = foldersHtml({ rootIsScanning: () => false }).match(/<button[^>]*>Start over…<\/button>/)?.[0] ?? "";
    expect(open).not.toContain('disabled=""');
  });

  it("puts running scans first, the folder list next and Start over last", () => {
    const html = foldersHtml();
    controlsHaveHoverHelp(html);
    const stop = html.indexOf(">Stop scan</button>");
    const list = html.indexOf("All project folders");
    const startOver = html.indexOf("Start over…");
    expect(stop).toBeGreaterThanOrEqual(0);
    expect(list).toBeGreaterThanOrEqual(0);
    expect(startOver).toBeGreaterThanOrEqual(0);
    expect(stop).toBeLessThan(list);
    expect(list).toBeLessThan(startOver);
    expect(html).toContain("Add projects…");
    expect(html).toContain("Refresh projects now");
    expect(html).toContain("Shrink Code Hangar&#x27;s data file");
    expect(html).toContain(">Active</button>");
    expect(html).toContain(">Paused</button>");
    expect(html).toContain('<em class="root-state-chip">Paused</em>');
    expect(html).toContain("Remove from Code Hangar…");
    expect(html).toContain("Reading files…");
    expect(html).not.toMatch(/Unregister|scan root|inventory|metadata|Registered folders|Workers:/i);
  });

  it("keeps the scan internals for Detailed view only", () => {
    expect(foldersHtml()).not.toContain("Parallel readers:");
    expect(foldersHtml({ detailed: true })).toContain("Parallel readers:");
  });

  it("turns the empty page into a next step instead of a dead end", () => {
    const html = foldersHtml({ roots: [], latestScanStatus: null, scanStatusList: [], rootIsScanning: () => false });
    expect(html).toContain("No project folders yet. Add projects and Code Hangar lists their folders here.");
    expect(html.match(/Add projects…/g)?.length).toBe(2);
    // One re-scan button on this page (the same one System offers), off until there's a folder.
    expect(html).not.toContain("Re-scan all folders");
    expect(html).toMatch(/disabled=""[^>]*>\s*Refresh projects now\s*<\/button>/);
  });

  it("shows folder-action refusals inline in an alert banner instead of status-bar-only", () => {
    const html = foldersHtml({
      actionError: "Code Hangar didn't start over because a backup, move or restore is still running.",
      onDismissActionError: () => {}
    });
    expect(html).toContain('role="alert"');
    expect(html).toContain("a backup, move or restore is still running.");
    expect(html).toContain(">Dismiss</button>");
  });

  it("names each scan step plainly and never says Done before the job completes", () => {
    const base = { state: "running", scanPhase: "estimating" };
    expect(scanPhaseLabel(base)).toBe("Counting files…");
    expect(scanPhaseLabel({ ...base, scanPhase: "scanning" })).toBe("Reading files…");
    expect(scanPhaseLabel({ ...base, scanPhase: "persisting" })).toBe("Saving results…");
    expect(scanPhaseLabel({ ...base, scanPhase: "finalizing" })).toBe("Adding up folder sizes…");
    expect(scanPhaseLabel({ state: "cancelling", scanPhase: "finalizing" })).toBe("Stopping…");
    expect(scanPhaseLabel({ state: "partial", scanPhase: "partial" })).toBe("Not fully scanned");
    expect(scanPhaseLabel({ state: "completed", scanPhase: "completed" })).toBe("Done");
    for (const state of ["running", "cancelling", "partial", "cancelled", "failed", "unknown"]) {
      for (const scanPhase of ["estimating", "scanning", "persisting", "finalizing", "cancelling", "partial", "completed"]) {
        expect(scanPhaseLabel({ state, scanPhase })).not.toBe("Done");
      }
    }
  });
});

describe("Protected files page", () => {
  const zones: ProtectedZone[] = [
    { id: 1, patternType: "glob", pattern: "**/.git/**", level: "no_preview", source: "builtin" },
    { id: 2, patternType: "glob", pattern: "**/.ssh/**", level: "no_preview", source: "builtin" },
    { id: 3, patternType: "glob", pattern: "**/.env", level: "no_preview", source: "builtin" },
    { id: 4, patternType: "glob", pattern: "**/*credential*", level: "no_preview", source: "builtin" },
    { id: 5, patternType: "glob", pattern: "**/*token*", level: "no_preview", source: "builtin" }
  ];

  it("reads the built-in rules as plain examples, with .ssh as the only never-shown rule", () => {
    expect(zones.map((zone) => protectedZoneRuleLabel(zone.pattern))).toEqual([
      "Anything inside a .git folder",
      "Anything inside a .ssh folder",
      "Any file named .env",
      "Any file with “credential” in its name",
      "Any file with “token” in its name"
    ]);
    expect(zones.map((zone) => protectedZoneLevelLabel(zone))).toEqual([
      "Can be shown if you allow it",
      "Never shown",
      "Can be shown if you allow it",
      "Can be shown if you allow it",
      "Can be shown if you allow it"
    ]);
    expect(protectedZoneRuleLabel("src/[a-z]?.txt")).toBe("src/[a-z]?.txt");
    expect(protectedZoneLevelLabel({ pattern: "x", level: "future_level" })).toBe("future_level");
  });

  it("keeps raw globs and level ids for Detailed view", () => {
    const props = {
      zones,
      zoneAllowSensitiveReveal: false,
      zoneRelaxNonStrongPreview: false,
      onVisibilityChange: () => undefined,
      zoneShowProtectedMetadata: false,
      setZoneShowProtectedMetadata: () => undefined
    };
    const simple = renderToStaticMarkup(createElement(SettingsProtectionView, props));
    const detailed = renderToStaticMarkup(createElement(SettingsProtectionView, { ...props, detailed: true }));
    controlsHaveHoverHelp(simple);
    expect(simple).toContain("Anything inside a .git folder");
    expect(simple).toContain("These rules are built into Code Hangar and can&#x27;t be changed here.");
    expect(simple).not.toContain("**/.git/**");
    expect(simple).not.toContain("no_preview");
    expect(simple).not.toMatch(/Protected Zone|non-strong|strong zones/i);
    expect(detailed).toContain("**/.git/**");
    expect(detailed).toContain("level no_preview");
  });
});

describe("Word list", () => {
  it("is plain in System and collapsed on Help & tutorials", () => {
    const card = renderToStaticMarkup(createElement(SettingsGlossaryCard));
    const collapsed = renderToStaticMarkup(createElement(SettingsGlossaryCard, { collapsible: true }));
    expect(card).toContain("Words Code Hangar uses");
    expect(card).toContain("Recovery folder");
    expect(collapsed).toMatch(/<details class="settings-disclosure settings-glossary">/);
    expect(collapsed).not.toMatch(/<details[^>]*\sopen/);
    controlsHaveHoverHelp(collapsed);
    for (const html of [card, collapsed]) {
      expect(html).not.toMatch(/inventory|metadata|holding area|Activity record/i);
    }
    expect(app).toContain("<SettingsGlossaryCard collapsible />");
    // Settings › System is its own lazy-loaded module; App mounts it for the System page.
    const systemView = readFileSync(new URL("../views/SettingsSystemView.tsx", import.meta.url), "utf8") as string;
    expect(systemView).toContain("<SettingsDiagnosticsExportCard />\n          <SettingsGlossaryCard />");
    expect(app).toContain("<SettingsSystemView");
  });
});
