// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { afterStoppedCheck, afterStoppedListing, BACKUP_STOPPED_BEFORE_COPYING_LINE, backUpForDelete, CHECK_EXPIRED_LINE, includesUnlisted, reviewDeleteDepsFromApi, watchedDeps, whenCheckExpires, type ReviewDeleteApi, type ReviewDeleteDeps } from "../reviewDeleteFlow";
import type { DeleteCheck, MutationProgress, OperationPlan, ReviewDeleteMode, UnlistedInclude } from "../types";
import {
  BACKUP_LISTING_NOTE,
  BACKUP_LISTING_STOP_HELP,
  BACKUP_LISTING_STOPPING_NOTE,
  backupListingTitle,
  CHECK_PROGRESS_NOTE,
  CHECK_STOP_HELP,
  CHECK_STOPPED,
  CHECK_STOPPING_NOTE,
  checkProgressPercent,
  checkProgressTitle,
  isCheckProgress,
  isStoppedCheck
} from "../unlistedWords";
import { DeleteFilesDialog, UnlistedCheckProgress } from "../views/DeleteFilesDialog";

// Review & clean › Delete, folders kept as one item : the
// check that lists ticked folders (node_modules, target, .venv…) can take minutes, so it
// shows where it is and has Stop, reusing the backup's progress and Stop
// (mutation_progress_status / mutation_cancel_current). Stop ends it with nothing kept, and
// the dialog goes back to nothing ticked with "Stopped. Nothing was checked or deleted."

const dialogSource = readFileSync(new URL("../views/DeleteFilesDialog.tsx", import.meta.url), "utf8") as string;

const OWN_AI = ["AI", "Second opinion", "second opinion", "Jev", "General AI"];
const TICKED: UnlistedInclude = { rebuildable: true, git: false, caches: false };
/** The shared caches' own tick (owner decision of 2 Oct 2026), on its own. */
const CACHES: UnlistedInclude = { rebuildable: false, git: false, caches: true };


function progress(phase: string, extra: Partial<MutationProgress> = {}): MutationProgress {
  return { phase, doneItems: 0, totalItems: 0, doneBytes: 0, totalBytes: 0, current: "", cancelling: false, ...extra };
}

function check(mode: ReviewDeleteMode, extra: Partial<DeleteCheck> = {}): DeleteCheck {
  return {
    previewId: mode === "backupThenDelete" ? null : `preview-${mode}`,
    digest: mode === "backupThenDelete" ? null : `v2:${"a".repeat(64)}`,
    mode,
    expiresAt: mode === "backupThenDelete" ? null : "2099-01-01T00:00:00Z",
    needsBackup: mode === "backupThenDelete",
    ready: { files: 2, folders: 1, bytes: 38, items: 2 },
    kept: [],
    drives: [{ drive: "C:", freedBytes: 38, recycleBin: { state: "fits" } }],
    folderWouldEmpty: false,
    backup: null,
    blocker: null,
    stayingLinks: [],
    stayingLinksTotal: 0,
    linkHold: null,
    ...extra
  } as DeleteCheck;
}

const stoppedCheck = (mode: ReviewDeleteMode) => check(mode, {
  previewId: null,
  digest: null,
  expiresAt: null,
  needsBackup: false,
  ready: { files: 0, folders: 0, bytes: 0, items: 0 },
  drives: [],
  blocker: { code: "stopped", message: CHECK_STOPPED }
});

const plan = {
  planId: "preview-3-1",
  target: { nodeId: 3, kind: "project", displayName: "app", path: "C:\\Temp\\app" },
  mutationScope: {
    fileCount: 2, fileBytes: 38, protectedFileCount: 0, protectedFileBytes: 0,
    retainedCount: 1, retainedPaths: ["node_modules"], unlistedFolderCount: 1, unlistedFolderPaths: ["node_modules"], linkCount: 0
  }
} as unknown as OperationPlan;

const never = () => new Promise<never>(() => undefined);
const idle: ReviewDeleteDeps = {
  check: never, confirm: never, start: never, pickFolder: never, backupFolderCheck: never, issueBackupToken: never, backupStart: never
};

describe("the progress words", () => {
  it("say where the check is, in the owner's words", () => {
    expect(checkProgressTitle(progress("listing", { current: "node_modules", doneItems: 12_340 }))).toBe("Listing node_modules… 12,340 files");
    expect(checkProgressTitle(progress("listing", { current: "web\\node_modules", doneItems: 1 }))).toBe("Listing web\\node_modules… 1 file");
    expect(checkProgressTitle(progress("listing"))).toBe("Listing the folders… 0 files");
    expect(checkProgressTitle(progress("checking", { doneItems: 3_100, totalItems: 12_340 }))).toBe("Checking files… 3,100 of 12,340");
    expect(checkProgressTitle(progress("checking"))).toBe("Checking files…");
    expect(checkProgressTitle(progress("rechecking", { doneItems: 3_100, totalItems: 12_342 }))).toBe("Making sure no file changed… 3,100 of 12,342");
    expect(checkProgressTitle(progress("rechecking", { doneItems: 12_342, totalItems: 12_342 }))).toBe("Finishing the check…");
    expect(checkProgressTitle(progress("checking", { doneItems: 1, totalItems: 3, cancelling: true }))).toBe("Stopping the check…");
  });

  it("say counting, not checking, before Back up, then delete reads the files", () => {
    expect(checkProgressTitle(progress("checking", { doneItems: 5, totalItems: 9 }), true)).toBe("Counting files… 5 of 9");
  });

  it("fill the bar only once the total is known", () => {
    expect(checkProgressPercent(progress("listing", { doneItems: 500 }))).toBeNull();
    expect(checkProgressPercent(progress("checking"))).toBeNull();
    expect(checkProgressPercent(progress("checking", { doneItems: 3_100, totalItems: 12_400 }))).toBe(25);
    expect(checkProgressPercent(progress("rechecking", { doneItems: 20, totalItems: 10 }))).toBe(100);
  });

  it("tell a check's progress from a backup's, move's or delete's", () => {
    for (const phase of ["listing", "checking", "rechecking"]) expect(isCheckProgress(progress(phase)), phase).toBe(true);
    for (const phase of ["backup", "move", "delete", "recycle"]) expect(isCheckProgress(progress(phase)), phase).toBe(false);
    expect(isCheckProgress(null)).toBe(false);
    expect(isStoppedCheck(stoppedCheck("noBackup"))).toBe(true);
    expect(isStoppedCheck(check("noBackup"))).toBe(false);
    expect(isStoppedCheck(null)).toBe(false);
  });

  it("say the same steps as step 1 when Back up, then delete lists the ticked folders first", () => {
    expect(backupListingTitle(progress("listing", { current: "node_modules", doneItems: 12_340 }))).toBe("Step 1 of 2 · Listing node_modules… 12,340 files");
    expect(backupListingTitle(progress("checking", { doneItems: 3_100, totalItems: 12_340 }))).toBe("Step 1 of 2 · Checking files… 3,100 of 12,340");
    expect(backupListingTitle(progress("checking", { doneItems: 1, totalItems: 2, cancelling: true }))).toBe("Stopping the backup…");
    expect(BACKUP_STOPPED_BEFORE_COPYING_LINE).toBe("You stopped the backup before anything was copied. Nothing was copied or deleted.");
  });

  it("carry no AI words: the Local edition shows them too", () => {
    const text = [
      CHECK_PROGRESS_NOTE, CHECK_STOPPING_NOTE, CHECK_STOP_HELP, CHECK_STOPPED,
      BACKUP_LISTING_NOTE, BACKUP_LISTING_STOPPING_NOTE, BACKUP_LISTING_STOP_HELP, BACKUP_STOPPED_BEFORE_COPYING_LINE,
      checkProgressTitle(progress("listing", { current: "node_modules" })),
      checkProgressTitle(progress("checking", { totalItems: 2 })),
      checkProgressTitle(progress("rechecking", { totalItems: 2 })),
      backupListingTitle(progress("listing", { current: "node_modules" }))
    ].join(" ");
    for (const word of OWN_AI) expect(new RegExp(`\\b${word}\\b`).test(text), word).toBe(false);
  });
});

describe("the progress panel", () => {
  const render = (shown: MutationProgress, stopping = false, countsOnly = false) =>
    renderToStaticMarkup(createElement(UnlistedCheckProgress, { progress: shown, countsOnly, stopping, onStop: () => undefined }));

  it("names the folder being listed and the files found, with Stop and no bar yet", () => {
    const html = render(progress("listing", { current: "node_modules", doneItems: 12_340 }));
    expect(html).toContain("<strong>Listing node_modules… 12,340 files</strong>");
    expect(html).not.toContain('role="progressbar"');
    expect(html).toMatch(/<button[^>]*data-help="Stops the check after the file it&#x27;s reading now\.[^"]*"[^>]*>.*Stop<\/button>/);
    expect(html).not.toMatch(/<button[^>]*disabled/);
    expect(html).toContain(CHECK_PROGRESS_NOTE);
    // The folder is in the line already: it isn't repeated as the file being read.
    expect(html).not.toContain("mutation-progress-current");
  });

  it("counts the files read against the total, with the file being read", () => {
    const html = render(progress("checking", { doneItems: 3_100, totalItems: 12_400, current: "node_modules/react/index.js" }));
    expect(html).toContain("<strong>Checking files… 3,100 of 12,400</strong>");
    expect(html).toContain('role="progressbar"');
    expect(html).toContain('aria-valuenow="25"');
    expect(html).toContain('style="width:25%"');
    expect(html).toContain("node_modules/react/index.js");
  });

  it("shows the press at once and can't be pressed twice", () => {
    for (const html of [render(progress("checking", { doneItems: 1, totalItems: 4 }), true), render(progress("checking", { doneItems: 1, totalItems: 4, cancelling: true }))]) {
      expect(html).toContain("<strong>Stopping the check…</strong>");
      expect(html).toMatch(/<button[^>]*disabled=""[^>]*>.*Stopping…<\/button>/);
      expect(html).toContain(CHECK_STOPPING_NOTE.replace(/'/g, "&#x27;"));
    }
  });

  it("says counting before a backup, and every button explains itself", () => {
    const html = render(progress("checking", { doneItems: 2, totalItems: 8 }), false, true);
    expect(html).toContain("Counting files… 2 of 8");
    for (const tag of html.match(/<button\b[^>]*>/g) ?? []) expect(tag).toMatch(/data-help="[^"]{20,}"/);
  });

  it("reads as step 1 of the backup when Back up, then delete lists the ticked folders", () => {
    const backup = (shown: MutationProgress, stopping = false) =>
      renderToStaticMarkup(createElement(UnlistedCheckProgress, { progress: shown, countsOnly: false, stopping, onStop: () => undefined, beforeBackup: true }));
    const listing = backup(progress("listing", { current: "node_modules", doneItems: 12_340 }));
    expect(listing).toContain("<strong>Step 1 of 2 · Listing node_modules… 12,340 files</strong>");
    expect(listing).toContain(BACKUP_LISTING_NOTE);
    expect(listing).toContain(`data-help="${BACKUP_LISTING_STOP_HELP}"`);
    const stopping = backup(progress("checking", { doneItems: 3, totalItems: 9 }), true);
    expect(stopping).toContain("<strong>Stopping the backup…</strong>");
    expect(stopping).toContain(BACKUP_LISTING_STOPPING_NOTE.replace(/'/g, "&#x27;"));
  });
});

describe("the calls", () => {
  it("say when a check lists ticked folders, forwarding each call exactly as made", async () => {
    const seen: string[] = [];
    const calls: unknown[][] = [];
    const deps: ReviewDeleteDeps = {
      ...idle,
      check: async (...args) => { calls.push(args); return check("noBackup"); },
      backupStart: async () => ({ backupId: 7, manifestPath: "", totalBytes: 0, verified: true, itemCount: 1 })
    };
    const watched = watchedDeps(deps, {
      listing: (running, countsOnly) => seen.push(running ? `start${countsOnly ? " counts" : ""}` : "end"),
      backedUp: () => seen.push("backedUp")
    });
    await watched.check(plan, "noBackup", null);
    await watched.check(plan, "noBackup", null, true);
    expect(seen).toEqual([]);
    await watched.check(plan, "backupThenDelete", null, false, TICKED);
    await watched.check(plan, "backupThenDelete", 7, false, TICKED);
    await watched.check(plan, "noBackup", null, false, { rebuildable: false, git: false, caches: false });
    // The shared caches' own tick is a ticked choice like the others: shown
    // while it lists, and forwarded exactly as made.
    await watched.check(plan, "backupThenDelete", null, false, CACHES);
    expect(seen).toEqual(["start counts", "end", "start", "end", "start counts", "end"]);
    expect(calls).toEqual([
      [plan, "noBackup", null],
      [plan, "noBackup", null, true],
      [plan, "backupThenDelete", null, false, TICKED],
      [plan, "backupThenDelete", 7, false, TICKED],
      [plan, "noBackup", null, false, { rebuildable: false, git: false, caches: false }],
      [plan, "backupThenDelete", null, false, CACHES]
    ]);
    await watched.backupStart(plan, "D:\\Backups", false, "t");
    expect(seen.at(-1)).toBe("backedUp");
  });

  it("end the listing even when the check fails, and never call a backup done that isn't", async () => {
    const seen: string[] = [];
    const deps: ReviewDeleteDeps = {
      ...idle,
      check: async () => { throw new Error("lost"); },
      backupStart: async () => ({ backupId: 7, manifestPath: "", totalBytes: 0, verified: false, itemCount: 1 })
    };
    const watched = watchedDeps(deps, { listing: (running) => seen.push(running ? "start" : "end"), backedUp: () => seen.push("backedUp") });
    await expect(watched.check(plan, "noBackup", null, false, TICKED)).rejects.toThrow("lost");
    await watched.backupStart(plan, "D:\\Backups", false, "t");
    expect(seen).toEqual(["start", "end"]);
  });

  it("switch from the backup to its check once every copy is checked", async () => {
    const seen: string[] = [];
    const deps: ReviewDeleteDeps = {
      ...idle,
      issueBackupToken: async () => "t",
      backupStart: async () => { seen.push("backup"); return { backupId: 7, manifestPath: "", totalBytes: 0, verified: true, itemCount: 1 }; },
      check: async () => { seen.push("check"); return stoppedCheck("backupThenDelete"); }
    };
    const watched = watchedDeps(deps, { listing: (running) => seen.push(running ? "listing" : "listed"), backedUp: () => seen.push("backedUp") });
    const outcome = await backUpForDelete(watched, plan, "D:\\Backups", false, false, TICKED);
    expect(seen).toEqual(["backup", "backedUp", "listing", "check", "listed"]);
    // A stopped check after the backup is still "backed up": the backup is real and stays.
    expect(outcome.kind).toBe("backedUp");
  });

  it("tell a backup stopped before any copy from one stopped while copying", async () => {
    const stoppedWith = (message: string) => backUpForDelete({
      ...idle,
      issueBackupToken: async () => "t",
      backupStart: async () => { throw new Error(message); }
    }, plan, "D:\\Backups", false, false, TICKED);
    expect(await stoppedWith("operation cancelled: You stopped the backup before anything was copied. Nothing was copied, and your originals stay where they are.")).toEqual({
      kind: "stopped",
      message: BACKUP_STOPPED_BEFORE_COPYING_LINE
    });
    expect(await stoppedWith("operation cancelled: You stopped the backup. Your originals stayed where they are. The partial copies left in D:\\Backups are not a backup, so choose an empty folder next time.")).toEqual({
      kind: "stopped",
      message: "You stopped the backup. Nothing was deleted. The copies already made in D:\\Backups aren't a backup yet, so use an empty folder next time."
    });
  });

  it("reach the backend's progress and Stop, the ones a backup uses", async () => {
    const calls: string[] = [];
    const api = {
      mutationProgressStatus: async () => { calls.push("status"); return progress("listing", { current: "node_modules" }); },
      mutationCancelCurrent: async () => { calls.push("cancel"); }
    } as unknown as ReviewDeleteApi;
    const wired = reviewDeleteDepsFromApi(api);
    expect(await wired.checkProgress?.()).toEqual(progress("listing", { current: "node_modules" }));
    await wired.stopCheck?.();
    expect(calls).toEqual(["status", "cancel"]);
    // A build without them reports nothing running and stops nothing.
    const bare = reviewDeleteDepsFromApi({} as ReviewDeleteApi);
    expect(await bare.checkProgress?.()).toBeNull();
    await expect(bare.stopCheck?.()).resolves.toBeUndefined();
  });

  // Product contract: the shared caches other programs use are
  // listed only with their own tick, so that tick must reach the check itself.
  it("send the caches tick to the check, and the count follows the tick", async () => {
    const seen: unknown[][] = [];
    const api = {
      mutationDeleteCheck: (...args: unknown[]) => {
        seen.push(args);
        const unlisted = args[4] as UnlistedInclude | undefined;
        return Promise.resolve(check("noBackup", {
          ready: { files: unlisted?.caches ? 5 : 2, folders: 1, bytes: 38, items: unlisted?.caches ? 5 : 2 }
        }));
      }
    } as unknown as ReviewDeleteApi;
    const wired = reviewDeleteDepsFromApi(api);
    const unticked = await wired.check(plan, "noBackup", null);
    const ticked = await wired.check(plan, "noBackup", null, false, CACHES);
    expect(unticked.ready.files).toBe(2);
    // The cache's files are only in the list the caches tick was checked with.
    expect(ticked.ready.files).toBe(5);
    expect(seen).toEqual([
      [plan, "noBackup", null],
      [plan, "noBackup", null, false, CACHES]
    ]);
    // And the tick is a ticked choice everywhere the other two are: it is a
    // listing that shows progress, and never re-read by itself after 5 minutes.
    expect(includesUnlisted(CACHES)).toBe(true);
    expect(whenCheckExpires(CACHES)).toBe("markExpired");
  });

  it("go back to nothing ticked after Stop, keeping only checks that can't be confirmed", () => {
    const counts = check("backupThenDelete");
    const held = check("noBackup");
    expect(afterStoppedListing({ backupThenDelete: counts, noBackup: held })).toEqual({
      unlisted: { rebuildable: false, git: false, caches: false, private: false, protected: false },
      checks: { backupThenDelete: counts }
    });
  });

  it("leave nothing ticked, nothing acknowledged and the backend's own reason after a Stop", () => {
    // The whole state a Stop leaves behind, in one piece: the dialog is as it was with nothing
    // ticked, so nothing can be confirmed by a press that was meant to stop.
    const back = afterStoppedCheck({ backupThenDelete: check("backupThenDelete"), noBackup: check("noBackup") }, stoppedCheck("noBackup"));
    expect(back.unlisted).toEqual({ rebuildable: false, git: false, caches: false, private: false, protected: false });
    expect(back.checks.noBackup).toBeUndefined();
    expect(back.acknowledged).toBe(false);
    expect(back.expired).toBe(false);
    expect(back.pastLinkHold).toBe(false);
    expect(back.note).toBe(CHECK_STOPPED);
    // A Stop the backend answered without a reason still clears the flags and says nothing false.
    expect(afterStoppedCheck({}, check("noBackup")).note).toBeNull();
    // And the dialog takes that whole state, rather than five separate decisions of its own.
    expect(dialogSource).toContain("afterStoppedCheck(untickedChecks.current, check)");
    expect(dialogSource).not.toContain("afterStoppedListing");
  });
});

describe("the Delete dialog", () => {
  const render = (initialChecks: Partial<Record<ReviewDeleteMode, DeleteCheck>>, initialMode: ReviewDeleteMode = "noBackup") =>
    renderToStaticMarkup(createElement(DeleteFilesDialog, {
      plan,
      target: { name: "app", kind: "project", path: "C:\\Temp\\app" },
      deps: idle,
      progress: null,
      onStop: () => undefined,
      onClose: () => undefined,
      onFinished: () => undefined,
      initialMode,
      initialChecks
    }));

  it("says a stopped check plainly, not as a refusal, and keeps the folders to tick", () => {
    const html = render({ noBackup: stoppedCheck("noBackup") });
    expect(html).not.toContain("delete-files-blocker");
    // The title carries its hover explanation (<Term>).
    expect(html).toMatch(/<legend><span class="term" tabindex="0" data-help="[^"]+"[^>]*>Folders kept as one item<\/span>/);
    const button = /<button[^>]*>Delete files permanently<\/button>/.exec(html)?.[0] ?? "";
    expect(button).toContain("disabled");
    expect(button).toContain(`data-help="${CHECK_STOPPED}"`);
  });

  it("polls the check's progress while it lists ticked folders, and stops it with the backup's Stop", () => {
    expect(dialogSource).toContain("const deps = useMemo<ReviewDeleteDeps>(() => watchedDeps(givenDeps, {");
    const polling = dialogSource.slice(dialogSource.indexOf("const listing = listingChecks > 0;"), dialogSource.indexOf("const stopCheck"));
    expect(polling).toContain("const read = givenDeps.checkProgress;");
    expect(polling).toContain("setCheckProgress(isCheckProgress(snapshot) ? snapshot : null)");
    expect(polling).toContain("window.setInterval(() => void poll(), 400)");
    expect(polling).toContain("window.clearInterval(timer)");
    expect(dialogSource).toContain("void givenDeps.stopCheck?.().catch(() => undefined);");
    // Stop shows only once the backend reports the check: a Stop before would be lost.
    expect(dialogSource).toContain("const checkLive = listing && checkProgress ? checkProgress : null;");
    expect(dialogSource).toContain("<UnlistedCheckProgress progress={checkLive} countsOnly={countsOnlyRef.current} stopping={stoppingCheck} onStop={stopCheck} />");
  });

  it("goes back to nothing ticked after Stop, with the plain line, and keeps the ticks after a re-check's Stop", () => {
    const runCheck = dialogSource.slice(dialogSource.indexOf("const runCheck"), dialogSource.indexOf("// Each mode reviews its own list"));
    expect(runCheck).toContain('if (isStoppedCheck(check) && stopped === "untick")');
    for (const step of ["afterStoppedCheck(untickedChecks.current, check)", "setUnlisted(back.unlisted)", "setChecks(back.checks)", "setPastLinkHold(back.pastLinkHold)", "setNote(back.note)"]) {
      expect(runCheck, step).toContain(step);
    }
    const tick = dialogSource.slice(dialogSource.indexOf("const tick = "), dialogSource.indexOf("const refusedForSize"));
    expect(tick).toContain("if (!includesUnlisted(unlisted)) untickedChecks.current = checks;");
    const recheck = dialogSource.slice(dialogSource.indexOf("const recheck"), dialogSource.indexOf("const pickMode"));
    expect(recheck).toContain('runCheck(previous.mode, backupId, "keep")');
    // Checking again after a Stop never says the files changed: there was no count before.
    expect(recheck).toContain("isStoppedCheck(previous) ? null : recheckChangeLine(previous, fresh)");
  });

  it("after a backup, a stopped check keeps the backup and offers Check again", () => {
    const runBackup = dialogSource.slice(dialogSource.indexOf("const runBackup"), dialogSource.indexOf("const chooseFolder"));
    expect(runBackup).toContain("if (isStoppedCheck(outcome.check)) {");
    expect(runBackup).toContain("setExpired(true);");
    expect(runBackup).toContain("setNote(`${CHECK_STOPPED} Your backup stays in ${outcome.folder}.`);");
  });

  it("holds the host busy only for the backup and the delete, never for a check", () => {
    expect(dialogSource).toContain('const fileActionRunning = step.kind === "backingUp" || step.kind === "deleting";');
    expect(dialogSource).toContain('const running = fileActionRunning || step.kind === "checkingAfterBackup";');
    expect(dialogSource).toContain("onBusyChange?.(fileActionRunning, modeRef.current);");
    // The check after the backup can't be closed (the backup's folder would go unsaid).
    expect(dialogSource).toContain("if (runningRef.current) return false;");
  });

  it("shows the backup's listing of the ticked folders with its own Stop, and a new run starts unpressed", () => {
    const running = dialogSource.slice(dialogSource.indexOf("{running ? ("), dialogSource.indexOf("{note ? ("));
    expect(running).toContain('step.kind === "backingUp" && isCheckProgress(progress) ? (');
    expect(running).toContain("<UnlistedCheckProgress progress={progress} countsOnly={false} stopping={stoppingCheck} onStop={stopCheck} beforeBackup />");
    // The backup's own copying keeps the backup's panel and Stop.
    expect(running).toContain("fileActionRunning && progress && !isCheckProgress(progress) ? (");
    const runBackup = dialogSource.slice(dialogSource.indexOf("const runBackup"), dialogSource.indexOf("const chooseFolder"));
    expect(runBackup).toContain("setStoppingCheck(false);");
    const watch = dialogSource.slice(dialogSource.indexOf("const deps = useMemo"), dialogSource.indexOf("const listing = listingChecks > 0;"));
    expect(watch).toContain("setStoppingCheck(false);");
  });

  // Adversarial review of 26 Sep 2026: the check a list gets again after 5 minutes listed and
  // read the ticked folders again each time, even with nobody at the screen (up to 50 GB twice).
  it("checks a plain list again by itself after 5 minutes, and only marks a list with ticked folders old", () => {
    expect(whenCheckExpires(TICKED)).toBe("markExpired");
    expect(whenCheckExpires({ rebuildable: false, git: true, caches: false })).toBe("markExpired");
    expect(whenCheckExpires({ rebuildable: false, git: false, caches: true })).toBe("markExpired");
    expect(whenCheckExpires({ rebuildable: false, git: false, caches: false })).toBe("checkAgain");
    expect(whenCheckExpires(undefined)).toBe("checkAgain");
    const expiry = dialogSource.slice(dialogSource.indexOf("const checkExpired"), dialogSource.indexOf("const pickMode"));
    expect(expiry).toContain('if (whenCheckExpires(unlisted) === "markExpired") {');
    expect(expiry).toContain("setExpired(true);");
    expect(expiry).toContain("setNote(CHECK_EXPIRED_LINE);");
    expect(expiry).toContain("window.setTimeout(checkExpired, wait)");
    expect(expiry).not.toContain("() => { void recheck(); }");
    // Delete pressed on a list that just turned old does the same, never a listing by itself.
    const runDelete = dialogSource.slice(dialogSource.indexOf("const runDelete"), dialogSource.indexOf("const title = deleteDialogTitle"));
    expect(runDelete).toContain("checkExpired();");
    expect(runDelete).not.toContain("recheck()");
    // The old list says so plainly, with Check again, which runs the check when pressed.
    expect(CHECK_EXPIRED_LINE).toBe("This check is more than 5 minutes old. Nothing was deleted.");
    expect(dialogSource).toContain('onClick={() => { setExpired(false); setNote(null); void recheck(); }}>Check again</button>');
  });

  it("stops a listing check when it closes, and waits for Stop before another way", () => {
    expect(dialogSource).toContain("if (listingRef.current > 0) void stopOnClose.current?.().catch(() => undefined);");
    expect(dialogSource).toContain('<fieldset className="delete-files-modes" disabled={running || listing}>');
    const pickMode = dialogSource.slice(dialogSource.indexOf("const pickMode"), dialogSource.indexOf("const runBackup"));
    expect(pickMode).toContain("if (running || listing || next === mode) return;");
  });
});

describe("the status line after a backup stopped before copying", () => {
  it("doesn't mention partial copies when nothing was copied", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toContain("const stoppedBeforeCopying = cancelled && /before anything was copied/.test(detail);");
    expect(app).toContain("\"You stopped the backup before anything was copied. Your originals stayed where they are.\"");
  });
});

describe("a refused delete that asks for a new check", () => {
  it("offers Check again next to the sentence that asks for it", () => {
    const dialog = readFileSync(new URL("../views/DeleteFilesDialog.tsx", import.meta.url), "utf8") as string;
    const failed = dialog.slice(dialog.indexOf("// A refused delete deletes nothing"), dialog.indexOf("const title = deleteDialogTitle"));
    expect(failed).toContain("} else if (/Press Check again/.test(outcome.message)) {");
    expect(failed).toContain("setExpired(true);");
    // The expired note is what renders the Check again button.
    expect(dialog).toContain("onClick={() => { setExpired(false); setNote(null); void recheck(); }}>Check again</button>");
  });
});
