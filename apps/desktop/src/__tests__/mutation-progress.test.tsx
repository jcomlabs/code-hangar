import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import {
  MutationProgressPanel,
  mutationProgressCopy,
  mutationProgressPercent
} from "../views/MutationProgress";
import { mutationMoveCompletionMessage, mutationMoveOutcome } from "../interactionFeedback";
import type { MutationMoveSummary, MutationProgress } from "../types";

const progress = (extra: Partial<MutationProgress> = {}): MutationProgress => ({
  phase: "backup",
  doneItems: 3,
  totalItems: 12,
  doneBytes: 512,
  totalBytes: 2048,
  current: "src/main.rs",
  cancelling: false,
  ...extra
});

describe("running backup and move progress", () => {
  it("names the work and reassures about what is NOT happening", () => {
    const backup = mutationProgressCopy(progress());
    expect(backup.title).toBe("Backing up");
    expect(backup.reassurance).toContain("Your originals stay where they are");

    const move = mutationProgressCopy(progress({ phase: "move" }));
    expect(move.title).toBe("Moving to the recovery folder");
    expect(move.reassurance).toContain("Nothing is deleted");
    expect(move.reassurance).toContain("can be restored from Recovery");
  });

  it("promises that a stop never cuts a file in half", () => {
    const copy = mutationProgressCopy(progress({ cancelling: true }));
    expect(copy.title).toBe("Stopping the backup…");
    expect(copy.reassurance).toContain("ever cut off halfway");
    expect(copy.reassurance).toContain("A stopped backup isn't a backup");
  });

  it("says what stopping a move really does: files go back where their place is free, and their copies stay", () => {
    const copy = mutationProgressCopy(progress({ phase: "move", cancelling: true }));
    expect(copy.title).toBe("Stopping the move…");
    expect(copy.reassurance).toContain("ever cut off halfway");
    // The backend puts a file back only when its original place is free
    // (CopyBackOutcome::OriginalOccupied stays held), so the promise is conditional.
    expect(copy.reassurance).toContain("Files already moved go back into the project if their place is still free");
    expect(copy.reassurance).toContain("Their copies stay in the recovery folder either way, so nothing is lost");
    expect(copy.reassurance).not.toContain("go back into the project, and");
    const html = renderToStaticMarkup(
      createElement(MutationProgressPanel, { progress: progress({ phase: "move" }), onCancel: () => {} })
    );
    expect(html).toContain("files already moved go back into the project if their place is still free");
    expect(html).toContain("Their copies stay in the recovery folder either way");
  });

  it("counts files and bytes, and says so when it has neither yet", () => {
    expect(mutationProgressCopy(progress()).counts).toBe("3 of 12 files · 512 B of 2.0 KB");
    expect(mutationProgressCopy(progress({ totalBytes: 0, doneBytes: 0 })).counts).toBe("3 of 12 files");
    expect(mutationProgressCopy(progress({ totalItems: 0, totalBytes: 0 })).counts).toBe("Preparing…");
  });

  it("measures by bytes, falls back to items, and never leaves 0–100", () => {
    expect(mutationProgressPercent(progress())).toBe(25);
    expect(mutationProgressPercent(progress({ totalBytes: 0, doneItems: 6, totalItems: 12 }))).toBe(50);
    expect(mutationProgressPercent(progress({ totalItems: 0, totalBytes: 0 }))).toBe(0);
    // A backup can copy more bytes than it planned (a file grew mid-run); the bar
    // must fill, not overflow its track.
    expect(mutationProgressPercent(progress({ doneBytes: 9999, totalBytes: 2048 }))).toBe(100);
  });

  it("renders a real progressbar with the current file and a way out", () => {
    const html = renderToStaticMarkup(
      createElement(MutationProgressPanel, { progress: progress(), onCancel: () => {} })
    );
    expect(html).toContain('role="progressbar"');
    expect(html).toContain('aria-valuenow="25"');
    expect(html).toContain("width:25%");
    expect(html).toContain("src/main.rs");
    expect(html).toContain("Stop");
  });

  it("disables the stop button once a stop is already on its way", () => {
    const html = renderToStaticMarkup(
      createElement(MutationProgressPanel, { progress: progress({ cancelling: true }), onCancel: () => {} })
    );
    expect(html).toContain("disabled");
    expect(html).toContain("Stopping…");
  });
});

describe("a stopped move reports what really happened", () => {
  const summary = (extra: Partial<MutationMoveSummary> = {}): MutationMoveSummary => ({
    operationId: 7,
    entries: [],
    spaceRecovered: 1024,
    moved: 4,
    skipped: 0,
    failed: 0,
    removedDirs: 0,
    removedLinks: 0,
    ...extra
  });

  it("says nothing was given up, because the held copies are kept", () => {
    // The whole safety argument: a stop puts the bytes back AND keeps the held
    // copies, so a return that fails part-way cannot lose anything. The message
    // has to carry that, or "stopped" gets heard as "half your project moved".
    const message = mutationMoveCompletionMessage(
      summary({ cancelled: true, notReached: 9, returnedToOrigin: 4 })
    );

    expect(message).toContain("You stopped the move");
    expect(message).toContain("4 files are back in the project");
    expect(message).toContain("their copies stay in the recovery folder too");
    expect(message).toContain("9 files were never touched");
    expect(message).toContain("Nothing was lost");
    expect(message).not.toContain("Moved 4 files to the recovery folder");
    expect(mutationMoveOutcome(summary({ cancelled: true })).stopped).toBe(true);
  });

  it("says plainly when a return was blocked, and that nothing was overwritten", () => {
    const message = mutationMoveCompletionMessage(
      summary({ cancelled: true, notReached: 2, returnedToOrigin: 1, returnBlocked: 3 })
    );

    expect(message).toContain("3 stayed in the recovery folder because something already occupies the original place");
    expect(message).toContain("nothing there was overwritten");
  });

  it("does not hide a return that failed, and says the copy in the recovery folder is intact", () => {
    const message = mutationMoveCompletionMessage(
      summary({ cancelled: true, returnedToOrigin: 0, returnFailed: 2 })
    );

    expect(message).toContain("2 couldn't be put back");
    expect(message).toContain("exactly as the move left them");
  });


  it("keeps the ordinary completion message for a move that ran to the end", () => {
    expect(mutationMoveCompletionMessage(summary())).toContain("Moved 4 files to the recovery folder");
    expect(mutationMoveOutcome(summary()).stopped).toBe(false);
  });
});

describe("running Review & clean delete progress (Screen 6)", () => {
  it("names each mode's step and never says nothing is deleted", () => {
    expect(mutationProgressCopy(progress({ phase: "backup" }), "backupThenDelete")).toMatchObject({ title: "Step 1 of 2 · Backing up…", reassurance: "Stop keeps your files where they are." });
    expect(mutationProgressCopy(progress({ phase: "delete" }), "backupThenDelete")).toMatchObject({ title: "Step 2 of 2 · Deleting…", reassurance: "Stop keeps the rest in the project." });
    expect(mutationProgressCopy(progress({ phase: "delete" }), "noBackup").title).toBe("Deleting permanently…");
    expect(mutationProgressCopy(progress({ phase: "delete" })).title).toBe("Deleting…");
    const recycle = mutationProgressCopy(progress({ phase: "recycle", doneItems: 3, totalItems: 12, totalBytes: 0 }), "recycleBin");
    expect(recycle).toEqual({ title: "Sending to the Recycle Bin…", reassurance: "Stop keeps the rest in the project.", counts: "3 of 12 items" });
    for (const phase of ["delete", "recycle"]) {
      for (const cancelling of [false, true]) {
        const copy = mutationProgressCopy(progress({ phase, cancelling }), "noBackup");
        expect(copy.reassurance).not.toContain("Nothing is deleted");
        expect(copy.reassurance).not.toContain("restored from Recovery");
      }
    }
  });

  it("says Stop finishes the file being deleted now", () => {
    expect(mutationProgressCopy(progress({ phase: "delete", cancelling: true }), "noBackup").title).toBe("Stopping after the file being deleted now…");
    const html = renderToStaticMarkup(createElement(MutationProgressPanel, { progress: progress({ phase: "delete" }), onCancel: () => {}, deleteMode: "noBackup" }));
    expect(html).toContain("Deleting permanently…");
    expect(html).toContain("Stops after the file being deleted now.");
    expect(html).not.toContain("Nothing is deleted");
  });

  it("leaves the backup and move wording unchanged when no delete is running", () => {
    expect(mutationProgressCopy(progress()).title).toBe("Backing up");
    expect(mutationProgressCopy(progress({ phase: "move" })).reassurance).toContain("Nothing is deleted");
  });
});
