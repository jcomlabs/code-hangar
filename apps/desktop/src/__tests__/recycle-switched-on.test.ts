// Send to the Recycle Bin is switched on : the
// stuck-send choices, the result lines for files not reached and for entries
// Windows also sent, the distinct kept reasons and the live chips.
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { keptCountPhrase, keptReasonLabel, recycleCardState, reviewDeleteOutcome } from "../reviewDeleteFlow";
import type { DeleteCheck, DeleteSummary, RecoveryOperation } from "../types";
import { InterruptedDeleteDialog, RECYCLE_STUCK_CHOICES, recycleSendIsStuck } from "../views/InterruptedDeleteDialog";
import { recycleStatusChipLabels } from "../views/RecoveryView";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;

function op(kind: string, error: string | null = null): RecoveryOperation {
  return { id: 8, kind, status: "executing", createdAt: "", error, totalItems: 3, doneItems: 1, pendingItems: 2, failedItems: 0 };
}

function summary(overrides: Partial<DeleteSummary> = {}): DeleteSummary {
  return {
    operationId: 5, mode: "recycleBin", doneFiles: 2, doneBytes: 10, recycleItems: 1,
    kept: [], failed: [], stopped: false, outcomeUnknown: false, folderEmpty: false, folderRemoved: false,
    freedByDrive: [], backup: null, putBack: null, notReached: 0, unreviewedSent: null,
    ...overrides
  };
}

describe("Send to the Recycle Bin is switched on", () => {
  it("is switched on in the engine", () => {
    expect(read("../../../../crates/hangar-mutation/src/recycle.rs")).toMatch(/pub const RECYCLE_MODE_READY:\s*bool\s*=\s*true;/);
  });

  it("maps the three stuck-send choices to the backend's recovery_resolve kinds, in plain words", () => {
    expect(RECYCLE_STUCK_CHOICES.map((choice) => choice.decision)).toEqual([
      "recycle_put_back",
      "recycle_remove_safety_names",
      "recycle_keep_safety_copies"
    ]);
    const lib = read("../../../../crates/hangar-api/src/lib.rs");
    for (const choice of RECYCLE_STUCK_CHOICES) {
      expect(lib).toContain(`"${choice.decision}"`);
      expect(choice.help.split(/\s+/).length).toBeLessThanOrEqual(30);
      expect(`${choice.label} ${choice.help}`).not.toMatch(/hard link|safety name|FileId|undo|resume/i);
    }
  });

  it("offers the choices only for a send that is still open after a check, or that recorded it couldn't prove where files went", () => {
    expect(recycleSendIsStuck([op("recycle")], false)).toBe(false);
    expect(recycleSendIsStuck([op("recycle")], true)).toBe(true);
    expect(recycleSendIsStuck([op("recycle", "Code Hangar couldn't prove where every file went.")], false)).toBe(true);
    expect(recycleSendIsStuck([op("delete_no_backup")], true)).toBe(false);
    const props = { targetName: () => "Payments API", showTechnical: false, checking: false, onCheck: () => undefined, onLater: () => undefined };
    const fresh = renderToStaticMarkup(createElement(InterruptedDeleteDialog, { ...props, operations: [op("recycle")], onRecycleChoice: () => undefined }));
    expect(fresh).not.toContain("Put files back in the project");
    const stuck = renderToStaticMarkup(createElement(InterruptedDeleteDialog, { ...props, operations: [op("recycle")], checkedOnce: true, onRecycleChoice: () => undefined }));
    for (const choice of RECYCLE_STUCK_CHOICES) expect(stuck).toContain(choice.label);
    expect(stuck).toContain("never deletes a file");
    for (const button of stuck.match(/<button[^>]*>/g) ?? []) expect(button).toContain("data-help=");
    // Without the handler (a build without file actions), no choices.
    const none = renderToStaticMarkup(createElement(InterruptedDeleteDialog, { ...props, operations: [op("recycle")], checkedOnce: true }));
    expect(none).not.toContain("Put files back in the project");
  });

  it("wires the choices to recovery_resolve from the interrupted-action card", () => {
    const app = read("../App.tsx");
    expect(app).toContain("onRecycleChoice={(decision) => void resolveRecovery(decision)}");
    expect(app).toContain("checkedOnce={recycleCheckedOnce}");
    expect(read("../api.ts")).toContain("recoveryResolve: (decision: RecoveryResolveDecision)");
  });

  it("names a name Windows reads differently and a full Recycle Bin apart from a long path", () => {
    expect(keptReasonLabel("nameReadDifferently")).toBe("name Windows would read as a different file");
    expect(keptReasonLabel("pathTooLong")).toBe("path too long for the Recycle Bin");
    expect(keptCountPhrase("nameReadDifferently", 2)).toContain("ends in a dot or space");
    expect(keptCountPhrase("wouldEmptyRecycleBin", 1)).toBe("1 that would make Windows empty older items from the Recycle Bin");
    const engine = read("../../../../crates/hangar-mutation/src/review_delete.rs");
    expect(engine).toContain('KeptReason::NameReadDifferently => "nameReadDifferently"');
    expect(engine).toContain('KeptReason::WouldEmptyRecycleBin => "wouldEmptyRecycleBin"');
  });

  it("says what Windows also sent with a folder, and which files were never reached", () => {
    const outcome = reviewDeleteOutcome(
      summary({ notReached: 3, unreviewedSent: { count: 1, examples: ["new.txt"] } }),
      { targetName: "Payments API", reviewedFiles: 5, reviewedItems: 3 }
    );
    expect(outcome.tone).toBe("stopped");
    expect(outcome.lines).toContain("Code Hangar stopped before 3 files, so they're still in the project. Press Check again to try again.");
    expect(outcome.lines).toContain("Windows also sent 1 item that wasn't in the checked list (new.txt), so Code Hangar stopped. It's in the Recycle Bin: you can restore it from there.");
    expect(outcome.actions).toContain("openRecycleBin");
    // The person's own Stop already says what is left.
    const stopped = reviewDeleteOutcome(summary({ stopped: true, notReached: 3 }), { targetName: "P", reviewedFiles: 5, reviewedItems: 3 });
    expect(stopped.lines.join(" ")).not.toContain("Code Hangar stopped before");
  });

  it("shows the card with each drive state, and hides it only when the mode isn't offered", () => {
    const base: DeleteCheck = {
      previewId: "p", digest: "v2:x", mode: "recycleBin", expiresAt: null, needsBackup: false,
      ready: { files: 2, folders: 0, bytes: 10, items: 2 }, kept: [],
      drives: [{ drive: "D:", freedBytes: 0, recycleBin: { state: "wouldEmptyOlder", olderBytes: 2048 } }],
      folderWouldEmpty: false, backup: null, blocker: null
    };
    const card = recycleCardState(base);
    expect(card.hidden).toBe(false);
    expect(card.disabledReason).toContain("empty about");
    expect(recycleCardState({ ...base, drives: [{ drive: "D:", freedBytes: 0, recycleBin: { state: "fits", limitBytes: 1024 } }] }).disabledReason).toBeNull();
    expect(recycleCardState({ ...base, drives: [{ drive: "D:", freedBytes: 0, recycleBin: { state: "notOffered" } }] }).hidden).toBe(true);
  });

  it("never shows a failed lookup as gone in the live chips", () => {
    expect(recycleStatusChipLabels([{ status: "unknown", count: 2 }])).toEqual(["Can't check where they are right now"]);
    expect(recycleStatusChipLabels([{ status: "inRecycleBin", count: 1 }, { status: "unknown", count: 2 }])).toEqual([
      "1 in the Recycle Bin",
      "2 can't be checked right now"
    ]);
    expect(read("../../../../crates/hangar-api/src/delete_flow.rs")).toContain('RecycleBinPresence::Unknown => "unknown"');
  });
});
