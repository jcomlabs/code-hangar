// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import type { AiTask } from "../aiTasks";
import { BEGINNER_HELP } from "../BeginnerHelp";
import type { PendingFileWrite } from "../editLifecycle";
import { RunningTasksButton, runningTasksButtonText } from "../RunningTasksButton";
import { runningTaskEntries, type RegisteredRunningTask, type RunningTaskActions, type RunningTaskSources } from "../runningTasks";
import type { ScanStatus } from "../types";
import { closeBlockedMessage } from "../useNativeCloseGuard";
import { mutationStopHelp } from "../views/MutationProgress";
import RunningTasksPanel, {
  AI_CANNOT_STOP,
  DEEP_SCAN_ADDING_STOP_HELP,
  DEEP_SCAN_READING_STOP_HELP,
  DEEP_SCAN_STARTING_STOP_HELP,
  DELETE_RECORD_REASON,
  describeRunningTask,
  FINAL_REMOVE_NOT_YET,
  FINAL_REMOVE_STOP_HELP,
  RESTORE_CANNOT_STOP,
  runningFor,
  runningTasksReturnFocus,
  SCAN_STOP_HELP,
  stopRunningTask,
  WINDOWS_QUESTION_REASON,
  WRITE_CANNOT_STOP
} from "../views/RunningTasksPanel";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const settings = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8") as string;
const buttonSource = readFileSync(new URL("../RunningTasksButton.tsx", import.meta.url), "utf8") as string;
const panelSource = readFileSync(new URL("../views/RunningTasksPanel.tsx", import.meta.url), "utf8") as string;
const appDialogs = readFileSync(new URL("../views/AppDialogs.tsx", import.meta.url), "utf8") as string;
const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
const decisionReview = readFileSync(new URL("../views/DecisionProviderReview.tsx", import.meta.url), "utf8") as string;

function sources(overrides: Partial<RunningTaskSources> = {}): RunningTaskSources {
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
    ...overrides
  };
}

function actions(overrides: Partial<RunningTaskActions> = {}): RunningTaskActions {
  return {
    stopMutation: vi.fn(),
    stopRestoreAll: vi.fn(),
    stopFinalRemove: vi.fn(),
    stopScan: vi.fn(),
    stopCheck: vi.fn(),
    stopCodex: vi.fn(),
    showDeepScan: vi.fn(),
    stopDeepScan: vi.fn(),
    openRecovery: vi.fn(),
    openAiRequests: vi.fn(),
    cancelStartOver: vi.fn(),
    confirm: vi.fn(async () => true),
    ...overrides
  };
}

function scan(jobId: string, state: string, extra: Partial<ScanStatus> = {}): ScanStatus {
  return {
    jobId,
    state,
    scanPhase: "scan",
    scannedFiles: 0,
    indexedDocuments: 0,
    startedAtMs: 1_000,
    updatedAtMs: 1_000,
    partial: false,
    rootIds: [1],
    rootPaths: ["C:\\synthetic\\Alpha"],
    message: "",
    ...extra
  };
}

function aiTask(key: string, status: AiTask["status"], extra: Partial<AiTask> = {}): AiTask {
  return { key, kind: "explain", title: "notes.md", status, seq: 1, runId: 1, ...extra };
}

const write: PendingFileWrite = { label: "Saving notes.md", startedAt: 5_000 };
const move = { label: "Moving the folder movebatch (40 files) to Recovery", startedAt: 2_000, task: "move" as const };

function kinds(input: RunningTaskSources, writes: PendingFileWrite[] = [], registered: RegisteredRunningTask[] = []) {
  return runningTaskEntries(input, writes, registered).map((entry) => entry.kind);
}

describe("the running-tasks registry", () => {
  it("is empty when nothing runs", () => {
    expect(runningTaskEntries(sources(), [], [])).toEqual([]);
  });

  it("lists a file write by its own label and start time", () => {
    const [entry] = runningTaskEntries(sources(), [write], []);
    expect(entry).toMatchObject({ kind: "write", write });
    const view = describeRunningTask(entry, sources(), actions());
    expect(view).toMatchObject({ label: "Saving notes.md", startedAt: 5_000, cannotStop: WRITE_CANNOT_STOP });
    expect(view.stop).toBeUndefined();
  });

  it("lists the running backup, move, restore or delete, and anything else that keeps file actions busy", () => {
    expect(kinds(sources({ runningMutation: move, mutationBusy: true }))).toEqual(["mutation"]);
    // Busy with nothing named: still listed, so Start over is never blocked by something unseen.
    expect(kinds(sources({ mutationBusy: true }))).toEqual(["mutation"]);
  });

  it("shows an unconfirmed permanent-delete record as a record, never as running work", () => {
    const record = sources({ mutationBusy: true, finalRemove: { jobId: null, batchId: null, executionUnknown: true, finished: false, progress: null, reason: "The last permanent delete was interrupted." } });
    const entries = runningTaskEntries(record, [], []);
    expect(entries.map((entry) => entry.kind)).toEqual(["deleteRecord"]);
    const open = vi.fn();
    const view = describeRunningTask(entries[0], record, actions({ openRecovery: open }));
    expect(view).toMatchObject({ tone: "attention", detail: "The last permanent delete was interrupted.", cannotStop: DELETE_RECORD_REASON });
    expect(view.stop).toBeUndefined();
    view.link?.run();
    expect(view.link?.label).toBe("Open Recovery");
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("lists active scans only, and the Find all my projects search once, under its scan job when it has one", () => {
    // Only the states that hold off Start over (rootIsScanning): the backend never reports "queued".
    const scans = [scan("a", "queued"), scan("b", "running"), scan("c", "cancelling"), scan("d", "completed"), scan("e", "failed")];
    expect(kinds(sources({ scans }))).toEqual(["scan", "scan"]);
    expect(app).toContain('() => scanStatusList.filter((status) => ["running", "cancelling"].includes(status.state)),');
    const deep = { stages: [], phase: "building" as const, projectsFound: 1, sessionsFound: 0, addedCount: 1, note: "", scanJobId: "b" };
    expect(kinds(sources({ scans, deepScan: deep }))).toEqual(["scan", "scan"]);
    expect(kinds(sources({ deepScan: { ...deep, scanJobId: null } }))).toEqual(["deepScan"]);
    expect(kinds(sources({ deepScan: { ...deep, phase: "done" } }))).toEqual([]);
  });

  it("lists the cleanup check, pending AI answers, waiting AI-app requests, a waiting start over and registered tasks", () => {
    const input = sources({
      check: { running: true, jobId: "plan-1", status: null, targetLabel: "Alpha" },
      aiTasks: [aiTask("explain:file:1", "pending"), aiTask("explain:file:2", "done")],
      aiRequestsWaiting: 2,
      startOverWaiting: true
    });
    const registered: RegisteredRunningTask[] = [{ id: "second-opinion:cleanupCheck", label: "Waiting for a second opinion from Jev" }];
    expect(kinds(input, [], registered)).toEqual(["check", "ai", "registered", "aiRequests", "startOver"]);
  });

  it("gives each mounted Second opinion review its own task id, so two of one place never collide", () => {
    expect(decisionReview).toContain("const reviewInstance = useId();");
    expect(decisionReview).toContain("id: `second-opinion:${where}:${reviewInstance}`,");
  });

  it("counts running and waiting work separately on the button", () => {
    const waiting = sources({ aiRequestsWaiting: 1, startOverWaiting: true });
    expect(runningTasksButtonText(runningTaskEntries(waiting, [], []), waiting)).toBe("2 waiting");
    const both = sources({ aiRequestsWaiting: 1, runningMutation: move, mutationBusy: true });
    expect(runningTasksButtonText(runningTaskEntries(both, [write], []), both)).toBe("2 running");
    const windows = sources({ runningMutation: { ...move, awaitingWindows: true }, mutationBusy: true });
    expect(runningTasksButtonText(runningTaskEntries(windows, [], []), windows)).toBe("1 waiting");
  });
});

describe("the running-tasks button", () => {
  it("is hidden while the list is empty", () => {
    expect(renderToStaticMarkup(createElement(RunningTasksButton, { sources: sources(), actions: actions() }))).toBe("");
  });

  it("shows how many tasks run, and opens a dialog", () => {
    const html = renderToStaticMarkup(createElement(RunningTasksButton, { sources: sources({ runningMutation: move, mutationBusy: true, scans: [scan("b", "running")] }), actions: actions() }));
    expect(html).toContain("2 running");
    expect(html).toContain('aria-haspopup="dialog"');
    expect(html).toContain('aria-label="Running tasks: 2 running"');
    expect(html).toContain("data-help=");
  });

  it("sits in the top bar between the brand and the actions", () => {
    expect(app).toMatch(/<RunningTasksButton sources=\{runningTaskSources\} actions=\{runningTaskActions\} \/>\n\s*<div className="topbar-actions">/);
  });

  it("opens the panel over any open dialog, and its question over the panel", () => {
    // Rendered into .app-shell, not inside the top bar, like the help popovers.
    expect(buttonSource).toContain("{open ? createPortal(");
    expect(buttonSource).toContain('document.querySelector<HTMLElement>(".app-shell") ?? document.body');
    // The layers useDialogFocusTrap reads: dialogs 10 < panel < its question < tour.
    const layer = (selector: string) => Number(new RegExp(`${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} \\{\\n  z-index: (\\d+);`).exec(styles)?.[1]);
    const dialogs = Number(/\n\.dialog-backdrop \{[^}]*z-index: (\d+);/.exec(styles)?.[1]);
    const panel = layer(".app-shell .dialog-backdrop.running-tasks-backdrop");
    const question = layer(".app-shell .dialog-backdrop.confirm-action-backdrop");
    const tour = Number(/\n\.tour-overlay \{[^}]*z-index: (\d+);/.exec(styles)?.[1]);
    expect(dialogs).toBe(10);
    expect(panel).toBeGreaterThan(dialogs);
    expect(question).toBeGreaterThan(panel);
    expect(tour).toBeGreaterThan(question);
    expect(appDialogs).toContain('<div className="dialog-backdrop confirm-action-backdrop" role="presentation" onMouseDown={onCancel}>');
  });

  it("returns focus to the top bar when the button that opened it is gone", () => {
    expect(panelSource).toContain("useDialogFocusTrap(onClose, () => runningTasksReturnFocus(opener))");
    expect(panelSource).toContain('focusable.find((element) => element.classList.contains("running-tasks-button")) ?? focusable[0] ?? null');
    expect(runningTasksReturnFocus(null, null)).toBeNull();
  });
});

describe("what × does", () => {
  it("asks before stopping a move halfway, with the move's own Stop words, then calls the existing cancel", async () => {
    const stopMutation = vi.fn();
    const confirm = vi.fn(async () => true);
    const input = sources({ runningMutation: move, mutationBusy: true, mutationProgress: { phase: "move", doneItems: 3, totalItems: 40, doneBytes: 0, totalBytes: 0, current: "a.txt", cancelling: false } });
    const [entry] = runningTaskEntries(input, [], []);
    const view = describeRunningTask(entry, input, actions({ stopMutation, confirm }));
    expect(view.stop?.help).toBe(mutationStopHelp({ phase: "move" }));
    expect(await stopRunningTask(view, confirm)).toBe(true);
    expect(confirm).toHaveBeenCalledWith(
      `Stop moving the folder movebatch (40 files) to Recovery?\n\n${mutationStopHelp({ phase: "move" })}`,
      expect.objectContaining({ tone: "danger", confirmLabel: "Stop", cancelLabel: "Keep going" })
    );
    expect(stopMutation).toHaveBeenCalledTimes(1);
  });

  it("says what stopping a delete's backup does for the way to delete chosen", () => {
    const backup = { phase: "backup", doneItems: 1, totalItems: 4, doneBytes: 0, totalBytes: 0, current: "", cancelling: false };
    const input = sources({ runningMutation: { label: "Deleting files from Alpha", startedAt: 1, task: "delete", deleteMode: "backupThenDelete" }, mutationBusy: true, mutationProgress: backup });
    const view = describeRunningTask(runningTaskEntries(input, [], [])[0], input, actions());
    expect(view.stop?.help).toBe(mutationStopHelp(backup, "backupThenDelete"));
    expect(view.stop?.help).not.toBe(mutationStopHelp(backup));
    // App names the way to delete when the delete dialog reports it is running.
    expect(app).toContain('task: "delete", deleteMode });');
  });

  it("asks again when the step moved on while the question was open, and stops only after the new words", async () => {
    const stopMutation = vi.fn();
    const backupProgress = { phase: "backup", doneItems: 4, totalItems: 4, doneBytes: 0, totalBytes: 0, current: "", cancelling: false };
    const running = { label: "Deleting files from Alpha", startedAt: 1, task: "delete" as const, deleteMode: "backupThenDelete" as const };
    let current = sources({ runningMutation: running, mutationBusy: true, mutationProgress: backupProgress });
    const view = describeRunningTask(runningTaskEntries(current, [], [])[0], current, actions({ stopMutation }), () => current);
    const confirm = vi.fn(async (_message: string) => {
      // While the first question is open, the backup ends and the delete starts.
      current = sources({ runningMutation: running, mutationBusy: true, mutationProgress: { ...backupProgress, phase: "delete" } });
      return true;
    });
    expect(await stopRunningTask(view, confirm)).toBe(true);
    expect(confirm).toHaveBeenCalledTimes(2);
    expect(confirm.mock.calls[1][0]).toContain(mutationStopHelp({ phase: "delete" }));
    expect(stopMutation).toHaveBeenCalledTimes(1);
  });

  it("stops nothing when the work ended or is already stopping by the time the question is answered", async () => {
    const stopMutation = vi.fn();
    const moving = { phase: "move", doneItems: 3, totalItems: 40, doneBytes: 0, totalBytes: 0, current: "", cancelling: false };
    let current = sources({ runningMutation: move, mutationBusy: true, mutationProgress: moving });
    const view = describeRunningTask(runningTaskEntries(current, [], [])[0], current, actions({ stopMutation }), () => current);
    expect(await stopRunningTask(view, vi.fn(async () => { current = sources(); return true; }))).toBe(false);
    current = sources({ runningMutation: move, mutationBusy: true, mutationProgress: moving });
    expect(await stopRunningTask(view, vi.fn(async () => { current = sources({ runningMutation: move, mutationBusy: true, mutationProgress: { ...moving, cancelling: true } }); return true; }))).toBe(false);
    expect(stopMutation).not.toHaveBeenCalled();
  });

  it("stops nothing when the question is answered Keep going", async () => {
    const stopMutation = vi.fn();
    const confirm = vi.fn(async () => false);
    const input = sources({ runningMutation: { ...move, task: "backup", label: "Backing up Alpha" }, mutationBusy: true, mutationProgress: { phase: "backup", doneItems: 1, totalItems: 4, doneBytes: 0, totalBytes: 0, current: "", cancelling: false } });
    const view = describeRunningTask(runningTaskEntries(input, [], [])[0], input, actions({ stopMutation, confirm }));
    expect(await stopRunningTask(view, confirm)).toBe(false);
    expect(stopMutation).not.toHaveBeenCalled();
  });

  it("does not press Stop twice while the work is already stopping", async () => {
    const stopMutation = vi.fn();
    const confirm = vi.fn(async () => true);
    const input = sources({ runningMutation: move, mutationBusy: true, mutationProgress: { phase: "move", doneItems: 3, totalItems: 40, doneBytes: 0, totalBytes: 0, current: "", cancelling: true } });
    const view = describeRunningTask(runningTaskEntries(input, [], [])[0], input, actions({ stopMutation }));
    expect(view.stop?.stopping).toBe(true);
    expect(await stopRunningTask(view, confirm)).toBe(false);
    expect(confirm).not.toHaveBeenCalled();
    expect(stopMutation).not.toHaveBeenCalled();
  });

  it("stops a scan or a cleanup check at once: both only read", async () => {
    const stopScan = vi.fn();
    const stopCheck = vi.fn();
    const confirm = vi.fn(async () => true);
    const input = sources({ scans: [scan("b", "running")], check: { running: true, jobId: "plan-1", status: null, targetLabel: "Alpha" } });
    const [scanEntry, checkEntry] = runningTaskEntries(input, [], []);
    const all = actions({ stopScan, stopCheck, nameScan: () => "Alpha" });
    const scanView = describeRunningTask(scanEntry, input, all);
    expect(scanView.label).toBe("Scanning Alpha");
    await stopRunningTask(scanView, confirm);
    await stopRunningTask(describeRunningTask(checkEntry, input, all), confirm);
    expect(confirm).not.toHaveBeenCalled();
    expect(stopScan).toHaveBeenCalledWith("b");
    expect(stopCheck).toHaveBeenCalledTimes(1);
  });

  it("uses the permanent delete's own Stop, which finishes only the current group, and says why when it can't yet", async () => {
    const stopFinalRemove = vi.fn();
    const running = { label: "Deleting 3 items permanently", startedAt: 1, task: "finalRemove" as const };
    const started = sources({ runningMutation: running, mutationBusy: true, finalRemove: { jobId: "job", batchId: "batch", executionUnknown: false, finished: false, progress: null, reason: null } });
    const view = describeRunningTask(runningTaskEntries(started, [], [])[0], started, actions({ stopFinalRemove }));
    expect(view.stop?.help).toBe(FINAL_REMOVE_STOP_HELP);
    expect(view.stop?.ask).toBe(true);
    await stopRunningTask(view, vi.fn(async () => true));
    expect(stopFinalRemove).toHaveBeenCalledTimes(1);
    const starting = sources({ runningMutation: running, mutationBusy: true });
    const notYet = describeRunningTask(runningTaskEntries(starting, [], [])[0], starting, actions());
    expect(notYet.stop).toBeUndefined();
    expect(notYet.cannotStop).toBe(FINAL_REMOVE_NOT_YET);
  });

  it("explains instead of stopping: a restore, a Windows question, an AI answer outside Codex", () => {
    // Even with the engine reporting progress, a restore never gets the backup/move Stop.
    const restore = sources({ runningMutation: { label: "Restoring a.txt from Recovery", startedAt: 1, task: "restore" }, mutationBusy: true, mutationProgress: { phase: "restore", doneItems: 0, totalItems: 1, doneBytes: 0, totalBytes: 0, current: "a.txt", cancelling: false } });
    const restoring = describeRunningTask(runningTaskEntries(restore, [], [])[0], restore, actions());
    expect(restoring).toMatchObject({ cannotStop: RESTORE_CANNOT_STOP });
    expect(restoring.stop).toBeUndefined();
    // Busy with nothing named: no Stop that could reach the wrong work.
    const unnamed = sources({ mutationBusy: true, mutationProgress: { phase: "move", doneItems: 0, totalItems: 1, doneBytes: 0, totalBytes: 0, current: "", cancelling: false } });
    expect(describeRunningTask(runningTaskEntries(unnamed, [], [])[0], unnamed, actions()).stop).toBeUndefined();
    const windows = sources({ runningMutation: { ...move, awaitingWindows: true }, mutationBusy: true });
    const asked = describeRunningTask(runningTaskEntries(windows, [], [])[0], windows, actions());
    expect(asked).toMatchObject({ tone: "waiting", cannotStop: WINDOWS_QUESTION_REASON, detail: "Waiting for your answer in a Windows window." });
    expect(asked.stop).toBeUndefined();
    const api = sources({ aiTasks: [aiTask("explain:file:1", "pending")] });
    expect(describeRunningTask(runningTaskEntries(api, [], [])[0], api, actions())).toMatchObject({ cannotStop: AI_CANNOT_STOP });
    const stopCodex = vi.fn();
    const codex = sources({ aiTasks: [aiTask("explain:file:1", "pending", { codex: true })] });
    expect(describeRunningTask(runningTaskEntries(codex, [], [])[0], codex, actions({ stopCodex })).stop?.run).toBe(stopCodex);
  });

  it("cancels a waiting start over with the same cancel, after a calm question", async () => {
    const cancelStartOver = vi.fn();
    const confirm = vi.fn(async () => true);
    const input = sources({ startOverWaiting: true });
    const view = describeRunningTask(runningTaskEntries(input, [], [])[0], input, actions({ cancelStartOver }));
    await stopRunningTask(view, confirm);
    expect(confirm).toHaveBeenCalledWith(expect.stringMatching(/^Cancel start over\?/), expect.objectContaining({ tone: "primary" }));
    expect(cancelStartOver).toHaveBeenCalledTimes(1);
  });

  it("opens the AI apps' request list from a waiting request", () => {
    const openAiRequests = vi.fn();
    const input = sources({ aiRequestsWaiting: 1 });
    const view = describeRunningTask(runningTaskEntries(input, [], [])[0], input, actions({ openAiRequests }));
    expect(view.label).toBe("1 request from AI apps waiting for your answer");
    view.link?.run();
    expect(openAiRequests).toHaveBeenCalledTimes(1);
  });
});

describe("Find all my projects can be stopped at every step", () => {
  const deep = (phase: "scanning" | "registering" | "building" | "done", extra: Record<string, unknown> = {}) =>
    ({ stages: [], phase, projectsFound: 3, sessionsFound: 0, addedCount: 0, note: "", ...extra });

  function deepView(phase: "scanning" | "registering" | "building" | "done", extra: Record<string, unknown> = {}, stopDeepScan = vi.fn()) {
    const input = sources({ deepScan: deep(phase, extra) });
    const [entry] = runningTaskEntries(input, [], []);
    return { view: describeRunningTask(entry, input, actions({ stopDeepScan })), stopDeepScan };
  }

  it("stops the reading of the AI apps' lists at once, without a question", async () => {
    const { view, stopDeepScan } = deepView("scanning");
    expect(view.stop).toMatchObject({ label: "Stop", help: DEEP_SCAN_READING_STOP_HELP, ask: false });
    expect(view.cannotStop).toBeUndefined();
    expect(view.link?.label).toBe("Show progress");
    const confirm = vi.fn(async () => true);
    expect(await stopRunningTask(view, confirm)).toBe(true);
    expect(confirm).not.toHaveBeenCalled();
    expect(stopDeepScan).toHaveBeenCalledTimes(1);
  });

  it("asks first while adding, and says what stays added", async () => {
    const { view, stopDeepScan } = deepView("registering");
    expect(view.stop).toMatchObject({ help: DEEP_SCAN_ADDING_STOP_HELP, ask: true });
    expect(DEEP_SCAN_ADDING_STOP_HELP).toContain("Projects already added stay added");
    const confirm = vi.fn(async () => true);
    expect(await stopRunningTask(view, confirm)).toBe(true);
    expect(confirm).toHaveBeenCalledWith(expect.stringContaining(DEEP_SCAN_ADDING_STOP_HELP), expect.anything());
    expect(stopDeepScan).toHaveBeenCalledTimes(1);
    // Keep going: nothing is stopped.
    const { view: again, stopDeepScan: notCalled } = deepView("registering");
    expect(await stopRunningTask(again, vi.fn(async () => false))).toBe(false);
    expect(notCalled).not.toHaveBeenCalled();
  });

  it("stops a scan that is starting or running with the same Stop the panel uses", async () => {
    const starting = deepView("building", { scanJobId: null });
    expect(starting.view.stop).toMatchObject({ help: DEEP_SCAN_STARTING_STOP_HELP, ask: false });
    await stopRunningTask(starting.view, vi.fn(async () => true));
    expect(starting.stopDeepScan).toHaveBeenCalledTimes(1);
    // A running scan the scan list hasn't caught up with yet.
    const running = deepView("building", { scanJobId: "job-9" });
    expect(running.view.stop).toMatchObject({ help: SCAN_STOP_HELP, ask: false });
    await stopRunningTask(running.view, vi.fn(async () => true));
    expect(running.stopDeepScan).toHaveBeenCalledTimes(1);
  });

  it("shows Stopping… once Stop was pressed, and draws the × in the panel", () => {
    const { view } = deepView("scanning", { stopRequested: true });
    expect(view.stop?.stopping).toBe(true);
    const input = sources({ deepScan: deep("scanning") });
    const html = renderToStaticMarkup(createElement(RunningTasksPanel, { entries: runningTaskEntries(input, [], []), sources: input, actions: actions(), firstSeen: new Map(), onClose: () => undefined }));
    expect(html).toContain("Finding all your projects");
    expect(html).toContain('aria-label="Stop: finding all your projects"');
    expect(html).toContain(">Show progress</button>");
    expect(panelSource).not.toContain("DEEP_SCAN_CANNOT_STOP");
  });

  it("asks again when adding turned into scanning while the question was open", async () => {
    const stopDeepScan = vi.fn();
    let current = sources({ deepScan: deep("registering") });
    const view = describeRunningTask(runningTaskEntries(current, [], [])[0], current, actions({ stopDeepScan }), () => current);
    const asked: string[] = [];
    const confirm = vi.fn(async (message: string) => {
      asked.push(message);
      current = sources({ deepScan: deep("building", { scanJobId: "job-1" }) });
      return true;
    });
    expect(await stopRunningTask(view, confirm)).toBe(true);
    expect(asked).toHaveLength(2);
    expect(asked[1]).toContain(SCAN_STOP_HELP);
    expect(stopDeepScan).toHaveBeenCalledTimes(1);
  });

  it("is wired to the flow's own Stop in App", () => {
    expect(app).toContain("stopDeepScan,\n    nameScan:");
    expect(app).toContain("onStop={() => void stopDeepScan()}");
    expect(app).toContain("api.projectDiscoveryFindAll(500, deepScanIncludeLoose, deepScanIncludeAgents, false, 0)");
    expect(app).toContain("await autoRegisterStrongCandidates(result, () => deepScanStopRef.current)");
    expect(app).toContain("await api.projectDiscoveryCancel();");
  });
});

describe("Start over is never blocked by something the panel can't show", () => {
  it("lists a way out for every state that turns Start over off", () => {
    // App turns Start over off while mutationBusy is on, and Settings while a scan runs.
    expect(app).toContain("startOverBlockedReason={mutationBusy\n");
    expect(settings).toContain("disabled={anyScanRunning || Boolean(startOverBlockedReason)}");
    const blockers: RunningTaskSources[] = [
      sources({ mutationBusy: true }),
      sources({ mutationBusy: true, runningMutation: move }),
      sources({ mutationBusy: true, finalRemove: { jobId: null, batchId: null, executionUnknown: true, finished: false, progress: null, reason: null } }),
      sources({ mutationBusy: true, runningMutation: { label: "Deleting files permanently", task: "finalRemove" }, finalRemove: { jobId: "j", batchId: "b", executionUnknown: true, finished: false, progress: null, reason: "A permanent delete is still running." } }),
      sources({ scans: [scan("b", "running")] })
    ];
    for (const blocked of blockers) {
      const entries = runningTaskEntries(blocked, [], []);
      expect(entries.length).toBeGreaterThan(0);
      for (const entry of entries) {
        const view = describeRunningTask(entry, blocked, actions());
        // Each one either stops, says why it can't, or links to where it is answered.
        expect(Boolean(view.stop || view.cannotStop || view.link)).toBe(true);
      }
    }
  });

  it("renders the blocker in the panel with its way out", () => {
    const record = sources({ mutationBusy: true, finalRemove: { jobId: null, batchId: null, executionUnknown: true, finished: false, progress: null, reason: "Code Hangar can't tell how the last permanent delete ended." } });
    const html = renderToStaticMarkup(createElement(RunningTasksPanel, { entries: runningTaskEntries(record, [], []), sources: record, actions: actions(), firstSeen: new Map(), onClose: () => undefined }));
    expect(html).toContain('role="dialog"');
    expect(html).toContain('aria-modal="true"');
    expect(html).toContain("A permanent delete Code Hangar can&#x27;t confirm");
    expect(html).toContain(">Open Recovery</button>");
    expect(html).toContain('aria-label="Close running tasks"');
    const scanning = sources({ scans: [scan("b", "running")] });
    const scanHtml = renderToStaticMarkup(createElement(RunningTasksPanel, { entries: runningTaskEntries(scanning, [], []), sources: scanning, actions: actions(), firstSeen: new Map(), onClose: () => undefined }));
    expect(scanHtml).toContain(">Stop</button>");
  });

  it("offers the panel next to a Start over that has to wait, and in the close guard", () => {
    expect(settings).toContain("onClick={openRunningTasks}");
    expect(settings).toContain("Show what&apos;s running");
    expect(app).toContain("resolveConfirm(false); openRunningTasks();");
    expect(closeBlockedMessage([{ label: "Saving notes.md", startedAt: 0 }], 1_000)).toContain("The running tasks button at the top of the window shows it");
  });
});

describe("running-tasks words", () => {
  it("counts time the way the close guard does", () => {
    expect(runningFor(12_400)).toBe("12 s");
    expect(runningFor(125_000)).toBe("2 min 5 s");
    expect(runningFor(14 * 60_000 + 3_000)).toBe("14 min");
  });

  it("has a two-paragraph concept help entry", () => {
    expect(BEGINNER_HELP.runningTasks.title).toBe("Running tasks");
    expect(BEGINNER_HELP.runningTasks.paragraphs).toHaveLength(2);
  });
});
