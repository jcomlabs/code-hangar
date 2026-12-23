// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { presentBackendMessage } from "../backendMessage";

/**
 * The sentences Review & clean's delete modes, the unfinished-action check,
 * Start over and the Viewer send back. Each is pinned to the Rust text it
 * comes from, so a change there fails here first, and each gets a plain
 * headline, a "nothing changed" line and a next step of its own.
 */
const rust = (relative: string) =>
  (readFileSync(new URL(`../../../../crates/${relative}`, import.meta.url), "utf8") as string).replace(/\r\n/g, "\n");

const deleteFlow = () => rust("hangar-api/src/delete_flow.rs");
const reviewDelete = () => rust("hangar-mutation/src/review_delete.rs");
const apiLib = () => rust("hangar-api/src/lib.rs");
const startOver = () => rust("hangar-api/src/start_over.rs");
const standalone = () => rust("hangar-api/src/standalone_doc.rs");

/** The source, with Rust's string-continuation and line wrapping folded. */
const folded = (source: string) => source.replace(/\\\n\s*/g, "").replace(/"\s*\n\s*"/g, "");

interface Case {
  raw: string;
  source: () => string;
  code: string;
  tone: string;
  headline: string;
  detail: string | null;
  nextStep: string | null;
}

const CASES: Case[] = [
  {
    raw: "Example projects aren't real folders, so there's nothing to delete. Nothing changed.",
    source: deleteFlow,
    code: "deleteExampleProject",
    tone: "refused",
    headline: "Example projects aren't real folders, so there's nothing to delete.",
    detail: "Nothing changed.",
    nextStep: null
  },
  {
    raw: "This check is more than 5 minutes old or was replaced by a newer one. Nothing was deleted. Press Check again.",
    source: deleteFlow,
    code: "deleteCheckGone",
    tone: "refused",
    headline: "This check is more than 5 minutes old or was replaced by a newer one.",
    detail: "Nothing was deleted.",
    nextStep: "Press Check again."
  },
  {
    raw: "Code Hangar needs a new confirmation for this delete: the last one was already used, has expired or was for another list. Nothing was deleted. Press Check again.",
    source: deleteFlow,
    code: "deleteConfirmationUsed",
    tone: "refused",
    headline: "Code Hangar needs a new confirmation for this delete.",
    detail: "The last one was already used, has expired or was for another list. Nothing was deleted.",
    nextStep: "Press Check again."
  },
  {
    raw: "The number of files you confirmed doesn't match the checked list, so nothing was deleted. Press Check again.",
    source: deleteFlow,
    code: "deleteCountMismatch",
    tone: "refused",
    headline: "The number of files you confirmed doesn't match the checked list.",
    detail: "Nothing was deleted.",
    nextStep: "Press Check again."
  },
  {
    raw: "Code Hangar isn't offering the Recycle Bin for these files. Nothing was sent.",
    source: deleteFlow,
    code: "recycleNotOffered",
    tone: "refused",
    headline: "Code Hangar isn't offering the Recycle Bin for these files.",
    detail: "Nothing was sent.",
    nextStep: null
  },
  {
    raw: "The backup made for this check no longer covers every file, so nothing was deleted. Press Check again, then back up again.",
    source: deleteFlow,
    code: "deleteBackupNoLongerCovers",
    tone: "refused",
    headline: "The backup made for this check no longer covers every file.",
    detail: "Nothing was deleted.",
    nextStep: "Press Check again, then back up again."
  },
  {
    raw: "Files changed since you checked them, so nothing was deleted. Press Check again.",
    source: deleteFlow,
    code: "deleteListMismatch",
    tone: "refused",
    headline: "Files changed since you checked them.",
    detail: "Nothing was deleted.",
    nextStep: "Press Check again."
  },
  {
    raw: "Code Hangar couldn't prepare this delete. Nothing was deleted. Press Check again.",
    source: deleteFlow,
    code: "deleteNotPrepared",
    tone: "failed",
    headline: "Code Hangar couldn't prepare this delete.",
    detail: "Nothing was deleted.",
    nextStep: "Press Check again."
  },
  {
    raw: "This delete doesn't match the list you confirmed, so nothing was deleted. Press Check again.",
    source: reviewDelete,
    code: "deleteListMismatch",
    tone: "refused",
    headline: "This delete doesn't match the list you confirmed.",
    detail: "Nothing was deleted.",
    nextStep: "Press Check again."
  },
  {
    raw: "A file in this list isn't inside the folder you checked, so nothing was deleted. Press Check again.",
    source: reviewDelete,
    code: "deleteListMismatch",
    tone: "refused",
    headline: "A file in this list isn't inside the folder you checked.",
    detail: "Nothing was deleted.",
    nextStep: "Press Check again."
  },
  {
    raw: "Tick the box to confirm these files can't be recovered. Nothing was deleted.",
    source: reviewDelete,
    code: "deleteNotAcknowledged",
    tone: "refused",
    headline: "Tick the box to confirm these files can't be recovered.",
    detail: "Nothing was deleted.",
    nextStep: null
  },
  {
    raw: "Back up, then delete needs the backup made for this check. Nothing was deleted.",
    source: reviewDelete,
    code: "deleteBackupRequired",
    tone: "refused",
    headline: "Back up, then delete needs the backup made for this check.",
    detail: "Nothing was deleted.",
    nextStep: null
  },
  {
    raw: "This way of deleting isn't available in this version of Code Hangar. Nothing was deleted.",
    source: reviewDelete,
    code: "deleteModeUnavailable",
    tone: "refused",
    headline: "This way of deleting isn't available in this version of Code Hangar.",
    detail: "Nothing was deleted.",
    nextStep: null
  },
  {
    raw: "A backup for a delete never includes private files: they stay in the project. Nothing was backed up.",
    source: apiLib,
    code: "deleteBackupNeverPrivate",
    tone: "refused",
    headline: "A backup for a delete never includes private files.",
    detail: "Private files stay in the project. Nothing was backed up.",
    nextStep: null
  },
  {
    raw: "An earlier Recycle Bin action still has safety copies to check, so Code Hangar didn't erase Recovery. Nothing changed. Decide what to do with the unfinished action first, or choose Keep Recovery.",
    source: startOver,
    code: "startOverRecycleSafety",
    tone: "refused",
    headline: "Code Hangar didn't erase Recovery: an earlier Recycle Bin action still has safety copies to check.",
    detail: "Nothing changed.",
    nextStep: "Decide what to do with the unfinished action first, or choose Keep Recovery."
  },
  {
    raw: "A file edited in Viewer has a save that didn't finish, so Code Hangar didn't erase Recovery. Nothing changed. Open that file in Viewer to put back the text from before or keep it as it is, or choose Keep Recovery.",
    source: startOver,
    code: "startOverViewerSave",
    tone: "refused",
    headline: "Code Hangar didn't erase Recovery: a file edited in Viewer has a save that didn't finish.",
    detail: "Nothing changed.",
    nextStep: "Open that file in Viewer to put back the text from before or keep it as it is, or choose Keep Recovery."
  },
  {
    raw: "Code Hangar can't open this location because it's written in an unusual way. Open the file from File Explorer instead.",
    source: standalone,
    code: "viewerUnusualSpelling",
    tone: "refused",
    headline: "Code Hangar can't open this location because it's written in an unusual way.",
    detail: null,
    nextStep: "Open the file from File Explorer instead."
  },
  {
    raw: "This folder is too broad to add as one project. Choose the project folder inside it instead. Nothing was added.",
    source: standalone,
    code: "broadFolderRefused",
    tone: "refused",
    headline: "This folder is too broad to add as one project.",
    detail: "Nothing was added.",
    nextStep: "Choose the project folder inside it instead."
  },
  {
    raw: "This file has other names (hard links) that Code Hangar can't check, so it doesn't change it here.",
    source: standalone,
    code: "viewerOtherNamesUnknown",
    tone: "refused",
    headline: "This file has other names (hard links) that Code Hangar can't check, so it doesn't change it here.",
    detail: null,
    nextStep: null
  }
];

describe("delete, Start over and Viewer sentences", () => {
  for (const item of CASES) {
    it(`presents "${item.raw.slice(0, 60)}…"`, () => {
      expect(folded(item.source()), "the Rust text changed").toContain(item.raw);
      const message = presentBackendMessage(item.raw);
      expect(message.code).toBe(item.code);
      expect(message.tone).toBe(item.tone);
      expect(message.headline).toBe(item.headline);
      expect(message.detail).toBe(item.detail);
      expect(message.nextStep).toBe(item.nextStep);
      expect(message.technical).toBe(item.raw);
    });
  }

  it("names the action for refusals without losing what didn't change", () => {
    const message = presentBackendMessage(
      "The number of files you confirmed doesn't match the checked list, so nothing was deleted. Press Check again.",
      { action: "delete these files" }
    );
    expect(message.headline).toBe("Couldn't delete these files: the number of files you confirmed doesn't match the checked list.");
    expect(message.detail).toBe("Nothing was deleted.");
  });

  it("keeps the reason an unusable backup gives, in plain words", () => {
    expect(reviewDelete()).toContain(
      '#[error("The backup made for this check can\'t be used ({0}). Nothing was deleted. Back up again, then delete.")]'
    );
    const message = presentBackendMessage(
      "The backup made for this check can't be used (The backup doesn't include C:\\Projects\\a.txt.). Nothing was deleted. Back up again, then delete."
    );
    expect(message.code).toBe("deleteBackupUnusable");
    expect(message.tone).toBe("refused");
    expect(message.headline).toBe("The backup made for this check can't be used.");
    expect(message.detail).toMatch(/^The backup doesn't include .*a\.txt\. Nothing was deleted\.$/);
    expect(message.nextStep).toBe("Back up again, then delete.");
  });

  it("reads a checked delete as information, never as a failure", () => {
    const source = apiLib();
    expect(source).toContain('"Checked: {} deleted and {} still in the project."');
    expect(source).toContain('"Checked: {} in the Recycle Bin and {} still in the project."');
    const settled = presentBackendMessage("Checked: 600 files were deleted and 640 are still in the project. Nothing else changed.");
    expect(settled.code).toBe("deleteChecked");
    expect(settled.tone).toBe("info");
    expect(settled.headline).toBe("Checked: 600 files were deleted and 640 are still in the project.");
    expect(settled.detail).toBe("Nothing else changed.");
    const sent = presentBackendMessage(
      "Checked: 5 items are in the Recycle Bin and 7 are still in the project. Windows had deleted 1 item, so Code Hangar put its files back. Nothing else changed."
    );
    expect(sent.code).toBe("deleteChecked");
    expect(sent.tone).toBe("info");
    expect(sent.detail).toBe("Windows had deleted 1 item, so Code Hangar put its files back. Nothing else changed.");
    const unresolved = presentBackendMessage(
      "Checked: 3 files were deleted and 1 is still in the project. Code Hangar can't confirm how the delete ended yet, so it won't delete any more or bring deleted files back. Backup, move, restore and delete stay off until it can."
    );
    expect(source).toContain("Code Hangar can't confirm how the delete ended yet, so it won't delete any more or bring deleted files back.");
    expect(unresolved.code).toBe("deleteCheckedUnresolved");
    expect(unresolved.tone).toBe("unknownOutcome");
    expect(unresolved.headline).toBe("Checked: 3 files were deleted and 1 is still in the project.");
  });

  it("points to the project that already lists a file", () => {
    const source = standalone();
    expect(source).toContain('"This file is also in your project {}. Open it there to edit it."');
    expect(source).toContain('"This file is in your project {}. Open it there to edit it. Nothing was changed."');
    const also = presentBackendMessage("This file is also in your project Payments API. Open it there to edit it.");
    expect(also.code).toBe("viewerFileInProject");
    expect(also.headline).toBe("This file is also in your project Payments API.");
    expect(also.detail).toBeNull();
    expect(also.nextStep).toBe("Open it there to edit it.");
    const refused = presentBackendMessage("This file is in your project Payments API. Open it there to edit it. Nothing was changed.", {
      action: "save"
    });
    expect(refused.headline).toBe("This file is in your project Payments API.");
    expect(refused.detail).toBe("Nothing was changed.");
  });
});
