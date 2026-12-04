// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import {
  CHECK_EXPIRED_LINE,
  SAME_DRIVE_ASK_BYTES,
  afterBackupLines,
  backUpForDelete,
  checksAfterModeSwitch,
  checksWithout,
  chooseBackupFolder,
  confirmAndDelete,
  deleteButtonLabel,
  deleteCheckBlockedReason,
  deleteDialogTitle,
  deleteSummaryLine,
  keptExamples,
  keptLine,
  msUntilCheckExpires,
  recheckChangeLine,
  recycleCardState,
  recycleDriveRefusal,
  reviewDeleteDepsFromApi,
  reviewDeleteOutcome,
  requiresNewBackupAfterRefusal,
  type ReviewDeleteDeps
} from "../reviewDeleteFlow";
import { interruptedDeleteChecked, INTERRUPTED_DELETE_LATER } from "../interactionFeedback";
import { interruptedDeleteNotice } from "../interruptedDeleteWords";
import type { BackupFolderCheck, DeleteCheck, DeleteSummary, OperationPlan, RecycleBinDriveState, ReviewDeleteMode } from "../types";

const flowSource = readFileSync(new URL("../reviewDeleteFlow.ts", import.meta.url), "utf8") as string;

const plan = { planId: "preview-17-1", target: { nodeId: 17, kind: "project", displayName: "Payments API", path: "C:\\Projects\\Payments API" } } as unknown as OperationPlan;

function check(mode: ReviewDeleteMode, extra: Partial<DeleteCheck> = {}): DeleteCheck {
  return {
    previewId: `preview-${mode}`,
    digest: `v2:${"a".repeat(64)}`,
    mode,
    expiresAt: new Date(Date.parse("2026-09-25T10:05:00Z")).toISOString(),
    needsBackup: false,
    ready: { files: 1240, folders: 86, bytes: 2_254_857_830, items: mode === "recycleBin" ? 12 : 1240 },
    kept: [],
    drives: [{ drive: "C:", freedBytes: mode === "recycleBin" ? 0 : 2_254_857_830, recycleBin: { state: "fits", limitBytes: 37 * 1024 ** 3, usedBytes: 0 } }],
    folderWouldEmpty: true,
    backup: null,
    blocker: null,
    ...extra
  };
}

function summary(mode: ReviewDeleteMode, extra: Partial<DeleteSummary> = {}): DeleteSummary {
  return {
    operationId: 7,
    mode,
    doneFiles: 1240,
    doneBytes: 2_254_857_830,
    recycleItems: mode === "recycleBin" ? 12 : null,
    kept: [],
    failed: [],
    stopped: false,
    outcomeUnknown: false,
    folderEmpty: false,
    freedByDrive: mode === "recycleBin" ? [] : [{ drive: "C:", freedBytes: 2_254_857_830 }],
    backup: mode === "backupThenDelete" ? { id: 31, folder: "D:\\Backups\\Payments API" } : null,
    putBack: null,
    ...extra
  };
}

/** Fake IPC that records every call in order. */
function fakeDeps(overrides: Partial<ReviewDeleteDeps> = {}) {
  const calls: string[] = [];
  const args: Record<string, unknown[][]> = {};
  const record = (name: string, value: unknown[]) => {
    calls.push(name);
    (args[name] ??= []).push(value);
  };
  const folder: BackupFolderCheck = { ok: true, sameDrive: false, drive: "D:", freeBytes: 10 * 1024 ** 3, neededBytes: 2 * 1024 ** 3, refusal: null };
  const deps: ReviewDeleteDeps = {
    check: async (...value) => { record("check", value); return check(value[1], value[2] !== null ? { backup: { id: value[2] as number, folder: "D:\\Backups\\Payments API", coveredFiles: 1240 } } : { needsBackup: value[1] === "backupThenDelete" }); },
    confirm: async (...value) => { record("confirm", value); return { grant: "grant-1", expiresAt: "2026-09-25T10:05:00Z" }; },
    start: async (...value) => { record("start", value); return summary(value[0].mode); },
    pickFolder: async (...value) => { record("pickFolder", value); return "D:\\Backups"; },
    backupFolderCheck: async (...value) => { record("backupFolderCheck", value); return folder; },
    issueBackupToken: async () => { record("issueBackupToken", []); return "token-1"; },
    backupStart: async (...value) => { record("backupStart", value); return { backupId: 31, manifestPath: "D:\\Backups\\manifest.json", totalBytes: 1, verified: true, itemCount: 1240 }; },
    ...overrides
  };
  return { deps, calls, args };
}

describe("Back up, then delete: exact call order", () => {
  it("picks, checks the folder, asks for a token, backs up for a delete, then checks with the backup", async () => {
    const { deps, calls, args } = fakeDeps();
    const choice = await chooseBackupFolder(deps, plan);
    expect(choice.kind).toBe("ready");
    if (choice.kind !== "ready") return;
    const backup = await backUpForDelete(deps, plan, choice.destination, choice.allowSameVolume);
    expect(backup.kind).toBe("backedUp");
    expect(calls).toEqual(["pickFolder", "backupFolderCheck", "issueBackupToken", "backupStart", "check"]);
    expect(args.check[0]).toEqual([plan, "backupThenDelete", 31]);
    if (backup.kind !== "backedUp") return;
    // The second click: one grant for this action, then start.
    const run = await confirmAndDelete(deps, backup.check, false);
    expect(run.kind).toBe("done");
    expect(calls.slice(5)).toEqual(["confirm", "start"]);
    expect(args.confirm[0]).toEqual([{ previewId: "preview-backupThenDelete", digest: `v2:${"a".repeat(64)}`, mode: "backupThenDelete", shownCount: 1240, acknowledged: false }]);
    expect(args.start[0]).toEqual([{ grant: "grant-1", previewId: "preview-backupThenDelete", digest: `v2:${"a".repeat(64)}`, mode: "backupThenDelete" }]);
  });

  it("marks an unusable backup as requiring a new check and backup after a consumed start grant", async () => {
    const refusal = "The backup made for this check can't be used (a copied file changed). Nothing was deleted.";
    const { deps } = fakeDeps({ start: async () => { throw new Error(refusal); } });
    const run = await confirmAndDelete(deps, check("backupThenDelete"), false);
    expect(run.kind).toBe("failed");
    if (run.kind !== "failed") return;
    expect(run.requiresNewBackup).toBe(true);
    expect(run.message).toContain("Nothing was deleted");
    expect(requiresNewBackupAfterRefusal(new Error(refusal))).toBe(true);
    expect(requiresNewBackupAfterRefusal(new Error("The backup made for this check no longer covers every file, so nothing was deleted. Press Check again, then back up again."))).toBe(true);
    expect(requiresNewBackupAfterRefusal(new Error("Windows denied access"))).toBe(false);
  });

  it("wires the backup as a delete backup that never includes private files", async () => {
    const seen: unknown[][] = [];
    const deps = reviewDeleteDepsFromApi({
      mutationDeleteCheck: async () => check("noBackup"),
      mutationDeleteConfirm: async () => ({ grant: "g", expiresAt: "" }),
      mutationDeleteStart: async () => summary("noBackup"),
      pickFolder: async () => null,
      mutationBackupFolderCheck: async () => ({ ok: true, sameDrive: false, drive: "D:", freeBytes: 1, neededBytes: 1 }),
      mutationTokenIssue: async (action) => { seen.push(["token", action]); return { token: "t" }; },
      mutationBackupStart: async (...value) => { seen.push(["backup", ...value]); return { backupId: 1, manifestPath: "", totalBytes: 0, verified: true, itemCount: 0 }; }
    });
    await deps.issueBackupToken();
    await deps.backupStart(plan, "D:\\Backups", true, "t");
    expect(seen).toEqual([["token", "enter_mutation_mode"], ["backup", plan, "D:\\Backups", "standard", true, false, "t", "delete"]]);
  });

  it("sends the ticked folders' size to the folder check, so the same-drive question uses the total", async () => {
    const { deps, args } = fakeDeps();
    await chooseBackupFolder(deps, plan, 5 * 1024 ** 3);
    expect(args.backupFolderCheck[0]).toEqual([plan, "D:\\Backups", 5 * 1024 ** 3]);
    const seen: unknown[][] = [];
    const wired = reviewDeleteDepsFromApi({
      mutationDeleteCheck: async () => check("noBackup"),
      mutationDeleteConfirm: async () => ({ grant: "g", expiresAt: "" }),
      mutationDeleteStart: async () => summary("noBackup"),
      pickFolder: async () => null,
      mutationBackupFolderCheck: async (...value) => { seen.push(value); return { ok: true, sameDrive: false, drive: "D:", freeBytes: 1, neededBytes: 1 }; },
      mutationTokenIssue: async () => ({ token: "t" }),
      mutationBackupStart: async () => ({ backupId: 1, manifestPath: "", totalBytes: 0, verified: true, itemCount: 0 })
    });
    await wired.backupFolderCheck(plan, "D:\\Backups", 7);
    await wired.backupFolderCheck(plan, "D:\\Backups");
    expect(seen).toEqual([[plan, "D:\\Backups", 7], [plan, "D:\\Backups"]]);
  });

  it("a closed picker is silent and calls nothing else", async () => {
    const { deps, calls } = fakeDeps({ pickFolder: async () => null });
    expect(await chooseBackupFolder(deps, plan)).toEqual({ kind: "cancelled" });
    expect(calls).toEqual([]);
  });

  it("a refused folder never copies anything", async () => {
    const { deps, calls } = fakeDeps({
      backupFolderCheck: async () => ({ ok: false, sameDrive: false, drive: "C:", freeBytes: 1, neededBytes: 2, refusal: { code: "insideProject", message: "This folder is inside Payments API, so the backup would be deleted with it. Pick a folder outside the project." } })
    });
    const choice = await chooseBackupFolder(deps, plan);
    expect(choice).toMatchObject({ kind: "refused", message: expect.stringContaining("inside Payments API") });
    expect(calls).toEqual(["pickFolder"]);
  });

  it("asks before a large backup on the same drive, and allows a small one there", async () => {
    const big = fakeDeps({ backupFolderCheck: async () => ({ ok: true, sameDrive: true, drive: "C:", freeBytes: 10 * 1024 ** 3, neededBytes: SAME_DRIVE_ASK_BYTES }) });
    expect((await chooseBackupFolder(big.deps, plan)).kind).toBe("askSameDrive");
    const small = fakeDeps({ backupFolderCheck: async () => ({ ok: true, sameDrive: true, drive: "C:", freeBytes: 10 * 1024 ** 3, neededBytes: SAME_DRIVE_ASK_BYTES - 1 }) });
    expect(await chooseBackupFolder(small.deps, plan)).toMatchObject({ kind: "ready", allowSameVolume: true });
    const other = fakeDeps();
    expect(await chooseBackupFolder(other.deps, plan)).toMatchObject({ kind: "ready", allowSameVolume: false });
  });

  it("a stopped backup never deletes and never checks", async () => {
    const { deps, calls } = fakeDeps({ backupStart: async () => { throw new Error("operation cancelled: You stopped the backup."); } });
    const outcome = await backUpForDelete(deps, plan, "D:\\Backups", false);
    expect(outcome).toEqual({ kind: "stopped", message: "You stopped the backup. Nothing was deleted. The copies already made in D:\\Backups aren't a backup yet, so use an empty folder next time." });
    expect(calls).toEqual(["issueBackupToken"]);
  });

  it("a failed or unchecked backup never deletes", async () => {
    const failed = fakeDeps({ backupStart: async () => { throw new Error("Not enough free space for this backup."); } });
    const outcome = await backUpForDelete(failed.deps, plan, "D:\\Backups", false);
    expect(outcome.kind).toBe("failed");
    if (outcome.kind === "failed") expect(outcome.message).toContain("Nothing was deleted.");
    expect(failed.calls).not.toContain("check");
    const unchecked = fakeDeps({ backupStart: async () => ({ backupId: 3, manifestPath: "", totalBytes: 0, verified: false, itemCount: 0 }) });
    expect((await backUpForDelete(unchecked.deps, plan, "D:\\Backups", false)).kind).toBe("failed");
    expect(unchecked.calls).not.toContain("check");
    expect(unchecked.calls).not.toContain("confirm");
  });

  it("Keep the files deletes nothing: the flow only deletes through confirmAndDelete", () => {
    expect(afterBackupLines(check("backupThenDelete"), "D:\\Backups\\Payments API")).toEqual({
      title: "Backup done: every copy checked.",
      body: "All 1,240 files are backed up in D:\\Backups\\Payments API. Delete them from the project now? Your backup stays until you delete it in Recovery.",
      changed: null
    });
    const changed = afterBackupLines(check("backupThenDelete", { kept: [{ reason: "notInBackup", count: 3, examples: [] }] }), "D:\\B");
    expect(changed.changed).toBe("3 files changed during the backup, so they stay in the project.");
    expect(changed.body.startsWith("1,240 files are backed up")).toBe(true);
  });

  it("never sets the page's backup or move state", () => {
    expect(flowSource).not.toMatch(/setMutationBackupId|setLastMutationMove|mutationBackupId\s*=|lastMutationMove\s*=/);
  });
});

describe("Recycle Bin and no-backup: confirm then start", () => {
  it("sends the tick only for Delete permanently, and one grant per action", async () => {
    for (const mode of ["recycleBin", "noBackup"] as const) {
      const { deps, calls, args } = fakeDeps();
      const run = await confirmAndDelete(deps, check(mode), true);
      expect(run.kind).toBe("done");
      expect(calls).toEqual(["confirm", "start"]);
      expect((args.confirm[0][0] as { acknowledged: boolean }).acknowledged).toBe(mode === "noBackup");
      expect((args.confirm[0][0] as { shownCount: number }).shownCount).toBe(1240);
    }
  });

  it("refuses without calling anything when the box isn't ticked, the check is blocked or has no list", async () => {
    const cases: [DeleteCheck, string][] = [
      [check("noBackup"), "Tick the box above first."],
      [check("noBackup", { blocker: { code: "linksOrCloud", message: "Code Hangar won't delete this list: it contains 2 links and 1 file synced by OneDrive. Nothing changed." }, previewId: null, digest: null }), "won't delete this list"],
      [check("backupThenDelete", { needsBackup: true, previewId: null, digest: null }), "Choose the backup folder first."],
      [check("recycleBin", { ready: { files: 0, folders: 0, bytes: 0, items: 0 } }), "Nothing here can be deleted"]
    ];
    for (const [value, reason] of cases) {
      const { deps, calls } = fakeDeps();
      const run = await confirmAndDelete(deps, value, false);
      expect(run.kind).toBe("refused");
      if (run.kind === "refused") {
        expect(run.message).toContain(reason);
        expect(run.message).toContain("Nothing was deleted.");
      }
      expect(calls).toEqual([]);
    }
  });

  it("a refused confirm never starts", async () => {
    const { deps, calls } = fakeDeps({ confirm: async () => { throw new Error("This check is more than 5 minutes old. Nothing was deleted."); } });
    const run = await confirmAndDelete(deps, check("recycleBin"), false);
    expect(run.kind).toBe("refused");
    expect(calls).toEqual([]);
  });

  it("the button label is always the backend's count", () => {
    expect(deleteButtonLabel("noBackup", check("noBackup"))).toBe("Delete 1,240 files permanently");
    expect(deleteButtonLabel("recycleBin", check("recycleBin"))).toBe("Send 1,240 files to the Recycle Bin");
    expect(deleteButtonLabel("backupThenDelete", check("backupThenDelete"))).toBe("Choose backup folder…");
    expect(deleteButtonLabel("backupThenDelete", check("backupThenDelete"), true)).toBe("Delete 1,240 files");
    expect(deleteCheckBlockedReason(check("noBackup"), true)).toBeNull();
  });
});

describe("cached checks", () => {
  it("drops every confirmable list on a mode switch: the backend holds only the last check", () => {
    const beforeBackup = check("backupThenDelete", { previewId: null, digest: null, needsBackup: true });
    const cached = { backupThenDelete: beforeBackup, recycleBin: check("recycleBin"), noBackup: check("noBackup") };
    expect(checksAfterModeSwitch(cached)).toEqual({ backupThenDelete: beforeBackup });
    expect(checksWithout(cached, "noBackup")).toEqual({ backupThenDelete: beforeBackup, recycleBin: cached.recycleBin });
    // The input is never changed in place.
    expect(Object.keys(cached)).toHaveLength(3);
  });
});

describe("expiry", () => {
  it("counts down to the backend's expiry and re-checks after it", () => {
    const value = check("noBackup");
    expect(msUntilCheckExpires(value, Date.parse("2026-09-25T10:04:00Z"))).toBe(60_000);
    expect(msUntilCheckExpires(value, Date.parse("2026-09-25T10:06:00Z"))).toBe(0);
    expect(msUntilCheckExpires(check("backupThenDelete", { expiresAt: null }), 0)).toBeNull();
    expect(msUntilCheckExpires(check("noBackup", { expiresAt: "not a time" }), 0)).toBe(0);
  });

  it("says when the number changed, and the fixed line when the re-check fails", () => {
    expect(recheckChangeLine(check("noBackup"), check("noBackup", { ready: { files: 1236, folders: 86, bytes: 1, items: 1236 } }))).toBe("The files changed: now 1,236 files.");
    expect(recheckChangeLine(check("noBackup"), check("noBackup"))).toBeNull();
    expect(CHECK_EXPIRED_LINE).toBe("This check is more than 5 minutes old. Nothing was deleted.");
  });
});

describe("words on the dialog", () => {
  it("titles and summarises per target", () => {
    expect(deleteDialogTitle({ name: "Payments API", kind: "project" })).toBe("Delete files from Payments API?");
    expect(deleteDialogTitle({ name: "cache", kind: "folder" })).toBe("Delete files from cache?");
    expect(deleteDialogTitle({ name: "model.bin", kind: "file" })).toBe("Delete model.bin?");
    expect(deleteSummaryLine(check("noBackup"), "C:\\Projects\\Payments API")).toBe("1,240 files in 86 folders · 2.1 GB · C:\\Projects\\Payments API");
  });

  it("names what stays, at most 8 names, then how many more", () => {
    const kept = [
      { reason: "private" as const, count: 3, examples: [".env", "id_rsa", "token.txt"] },
      { reason: "shared" as const, count: 9, examples: ["a", "b", "c", "d", "e", "f", "g", "h", "i"] },
      { reason: "inUse" as const, count: 2, examples: ["app.log", "db.sqlite"] }
    ];
    expect(keptLine(kept)).toBe("14 items stay where they are: 3 private files, 9 shared files, 2 in use by another program.");
    expect(keptLine(kept, "result")).toBe("14 items stayed in the project: 3 private files, 9 shared files, 2 in use by another program.");
    expect(keptLine([])).toBeNull();
    const examples = keptExamples(kept);
    expect(examples.rows).toHaveLength(8);
    expect(examples.rows[0]).toEqual({ name: ".env", reason: "private file" });
    expect(examples.rows[3]).toEqual({ name: "a", reason: "shared with another project" });
    expect(examples.more).toBe(6);
  });

  it("gives every Recycle Bin drive state its reason, and hides the card when it isn't offered", () => {
    const states: RecycleBinDriveState[] = ["fits", "tooBig", "off", "removable", "notNtfs", "policyOff", "unknownLimit", "wouldEmptyOlder", "noSafetyFolder", "elevated", "notOffered"];
    const reasons = new Set<string>();
    for (const state of states) {
      const reason = recycleDriveRefusal("D:", { state, limitBytes: 1024 ** 3, olderBytes: 3 * 1024 ** 3 });
      if (state === "fits") expect(reason).toBeNull();
      else {
        expect((reason ?? "").length, state).toBeGreaterThan(20);
        reasons.add(reason ?? "");
      }
    }
    // Every refusal says its own reason.
    expect(reasons.size).toBe(states.length - 1);
    expect(recycleDriveRefusal("D:", { state: "off" })).toBe("The Recycle Bin is off on D:.");
    expect(recycleDriveRefusal("D:", { state: "removable" })).toBe("D: is a removable drive, and Windows deletes files there outright.");
    expect(recycleDriveRefusal("C:", { state: "wouldEmptyOlder", olderBytes: 3 * 1024 ** 3 })).toBe("Sending these would make Windows empty about 3.0 GB of older items from your Recycle Bin, so Code Hangar won't send them. Empty the Recycle Bin yourself first, or choose another way.");
    expect(recycleCardState(check("recycleBin", { drives: [{ drive: "C:", freedBytes: 0, recycleBin: { state: "notOffered" } }] })).hidden).toBe(true);
    expect(recycleCardState(check("recycleBin", { drives: [{ drive: "C:", freedBytes: 0 }] })).hidden).toBe(true);
    expect(recycleCardState(null).hidden).toBe(true);
    const fits = recycleCardState(check("recycleBin", { kept: [{ reason: "tooBigForRecycleBin", count: 2, examples: [] }], drives: [{ drive: "D:", freedBytes: 0, recycleBin: { state: "fits", limitBytes: 1024 ** 3 } }] }));
    expect(fits).toEqual({ hidden: false, disabledReason: null, lines: ["Fits in the Recycle Bin on D: (limit 1.0 GB).", "2 items are too big for the Recycle Bin on D: (limit 1.0 GB), so they'd stay in the project."], settingsMissing: false });
    const off = recycleCardState(check("recycleBin", { drives: [{ drive: "C:", freedBytes: 0, recycleBin: { state: "fits" } }, { drive: "D:", freedBytes: 0, recycleBin: { state: "off" } }] }));
    expect(off.disabledReason).toBe("The Recycle Bin is off on D:.");
    expect(off.settingsMissing).toBe(false);
  });

  // Live walk of 13 Nov 2026: on a new Windows the Recycle Bin option stayed off, with only
  // advice to open Windows' own settings. The card now offers to open them, then check again.
  it("offers to open the Recycle Bin settings when Windows hasn't made them yet", () => {
    const missing = recycleCardState(check("recycleBin", { drives: [{ drive: "C:", freedBytes: 0, recycleBin: { state: "unknownLimit" } }] }));
    expect(missing.settingsMissing).toBe(true);
    expect(missing.disabledReason).toContain("Open the Recycle Bin settings, press OK there, then Check again");
    const dialog = readFileSync(new URL("../views/DeleteFilesDialog.tsx", import.meta.url), "utf8") as string;
    expect(dialog).toContain("deps.openRecycleBinSettings?.()");
    expect(dialog).toContain(">Open Recycle Bin settings</button>");
    expect(dialog).toContain('void runCheck("recycleBin")');
    const api = readFileSync(new URL("../api.ts", import.meta.url), "utf8") as string;
    expect(api).toContain('call<void>("recycle_bin_open_properties")');
  });
});

describe("result card (Screen 7)", () => {
  const context = { targetName: "Payments API", reviewedFiles: 1240, reviewedItems: 12 };

  it("says what each mode did, and what it freed", () => {
    expect(reviewDeleteOutcome(summary("backupThenDelete"), context)).toEqual({
      tone: "done",
      title: "Deleted 1,240 files from Payments API.",
      lines: ["Your backup is in D:\\Backups\\Payments API, every copy checked.", "About 2.1 GB freed on C:."],
      actions: ["openBackupFolder", "checkAgain"],
      freedBytes: 2_254_857_830
    });
    const recycled = reviewDeleteOutcome(summary("recycleBin"), context);
    expect(recycled.title).toBe("Sent 1,240 files to the Recycle Bin (12 items).");
    expect(recycled.lines).toEqual(["You can restore them from the Recycle Bin until it's emptied. The space is freed when it's emptied."]);
    expect(recycled.actions).toContain("openRecycleBin");
    // The Recycle Bin frees nothing until it's emptied, so no freed headline.
    expect(recycled.freedBytes).toBe(0);
    const gone = reviewDeleteOutcome(summary("noBackup"), context);
    expect(gone.title).toBe("Deleted 1,240 files permanently from Payments API.");
    expect(gone.lines).toEqual(["About 2.1 GB freed on C:."]);
  });

  it("reports stops per mode with what is still in the project", () => {
    expect(reviewDeleteOutcome(summary("backupThenDelete", { stopped: true, doneFiles: 600 }), context).title).toBe("You stopped the delete. 600 files were deleted; your backup has them. 640 are still in the project.");
    expect(reviewDeleteOutcome(summary("recycleBin", { stopped: true, recycleItems: 5 }), context).title).toBe("You stopped it. 5 items are in the Recycle Bin. 7 are still in the project.");
    expect(reviewDeleteOutcome(summary("noBackup", { stopped: true, doneFiles: 600 }), context).title).toBe("You stopped the delete. 600 files were deleted for good. 640 are still in the project.");
  });

  it("says an unknown ending plainly and offers nothing to press", () => {
    const unknown = reviewDeleteOutcome(summary("noBackup", { outcomeUnknown: true }), context);
    expect(unknown).toEqual({
      tone: "unknown",
      title: "Code Hangar can't confirm how the delete ended.",
      lines: ["Don't start it again. File actions are paused until the check finishes."],
      actions: [],
      freedBytes: 0
    });
  });

  it("adds kept, failed, empty-folder and put-back lines", () => {
    const busy = reviewDeleteOutcome(summary("noBackup", {
      kept: [{ reason: "private", count: 3, examples: [] }],
      failed: [{ reason: "inUse", count: 3, examples: ["app.log"] }]
    }), context);
    expect(busy.lines).toContain("3 items stayed in the project: 3 private files.");
    expect(busy.lines).toContain("Couldn't delete 3 files: in use by another program. They're still in the project. Close that program, press Check again and delete again.");
    const empty = reviewDeleteOutcome(summary("noBackup", { folderEmpty: true, folderRemoved: true }), context);
    expect(empty.lines).toContain("The project folder is now empty and was removed. Payments API stays in your list as Folder not found.");
    expect(empty.actions).toContain("removeFromCodeHangar");
    const removed = reviewDeleteOutcome(summary("noBackup", { folderEmpty: true }), { ...context, removedFrom: "your AI apps and Code Hangar" });
    expect(removed.lines).toContain("Payments API is removed from your AI apps and Code Hangar.");
    expect(removed.actions).not.toContain("removeFromCodeHangar");
    const putBack = reviewDeleteOutcome(summary("recycleBin", { recycleItems: 5, putBack: { item: "build", count: 40 } }), context);
    expect(putBack.tone).toBe("stopped");
    expect(putBack.title).toBe("Windows deleted build instead of sending it to the Recycle Bin, so Code Hangar put its files back in the project and stopped.");
    expect(putBack.lines[0]).toBe("5 items were sent before that.");
  });

  it("says removed only when the folder's path is gone, and project folder only for a project", () => {
    const emptyOnly = reviewDeleteOutcome(summary("noBackup", { folderEmpty: true, folderRemoved: false }), context);
    expect(emptyOnly.lines).toContain("The project folder is now empty.");
    expect(emptyOnly.lines.join(" ")).not.toContain("removed");
    const folder = { ...context, targetKind: "folder" as const };
    const folderEmpty = reviewDeleteOutcome(summary("noBackup", { folderEmpty: true, folderRemoved: false }), folder);
    expect(folderEmpty.lines).toContain("The folder is now empty.");
    expect(folderEmpty.actions).not.toContain("removeFromCodeHangar");
    const folderGone = reviewDeleteOutcome(summary("noBackup", { folderEmpty: true, folderRemoved: true }), folder);
    expect(folderGone.lines).toContain("The folder is now empty and was removed.");
    expect(folderGone.lines.join(" ")).not.toContain("project folder");
  });

  it("names files kept on a drive where a delete can't be confirmed", () => {
    expect(keptLine([{ reason: "unprovableDrive", count: 2, examples: [] }])).toContain("2 on a drive Code Hangar can't delete from");
  });

  it("flags a refused delete whose check the backend no longer holds", async () => {
    const gone = "This check is more than 5 minutes old or was replaced by a newer one. Nothing was deleted. Press Check again.";
    const { deps } = fakeDeps({ confirm: async () => { throw new Error(gone); } });
    const run = await confirmAndDelete(deps, check("recycleBin"), false);
    expect(run.kind).toBe("refused");
    expect(run.kind !== "done" && run.reviewGone).toBe(true);
    const other = fakeDeps({ confirm: async () => { throw new Error("The number of files you confirmed doesn't match the checked list, so nothing was deleted. Press Check again."); } });
    const mismatch = await confirmAndDelete(other.deps, check("recycleBin"), false);
    expect(mismatch.kind !== "done" && mismatch.reviewGone).toBe(false);
  });
});

describe("start-up after an interrupted delete (Screen 9)", () => {
  it("never says undid, and names what it won't do", () => {
    const notice = interruptedDeleteNotice("delete_after_backup", "Payments API", { done: 600, total: 1240 });
    expect(notice.title).toBe("An earlier delete didn't finish.");
    expect(notice.body).toBe("Code Hangar was stopped while deleting files from Payments API (600 of 1,240 done; your backup has them). It won't delete any more or bring deleted files back.");
    expect(notice.checkLabel).toBe("Check what was deleted");
    const recycle = interruptedDeleteNotice("recycle", "Payments API");
    expect(recycle.title).toBe("An earlier Recycle Bin action didn't finish.");
    expect(recycle.checkLabel).toBe("Check where the files are");
    expect(interruptedDeleteChecked("delete_no_backup", { deleted: 600, stillInProject: 640 })).toBe("Checked: 600 files were deleted and 640 are still in the project. Nothing else changed.");
    expect(interruptedDeleteChecked("recycle", { inRecycleBin: 5, stillInProject: 7, putBackItems: 1 })).toBe("Checked: 5 items are in the Recycle Bin, 7 are still in the project. Windows had deleted 1 item, so Code Hangar put its files back.");
    expect(INTERRUPTED_DELETE_LATER).toBe("Nothing changes now. Backup, move, restore and delete stay off until you decide.");
    for (const text of [notice.body, recycle.body, INTERRUPTED_DELETE_LATER]) expect(text.toLowerCase()).not.toContain("undid");
  });
});
