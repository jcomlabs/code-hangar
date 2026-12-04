import { describe, expect, it } from "vitest";

import {
  backupDisclosure,
  moveConfirmation,
  moveDriveConsequence,
  mutationMoveCompletionMessage,
  pinFailureMessage,
  pinSuccessMessage,
  postActionHoverHelp,
  scanRootToggleFailureMessage,
  scanRootToggleMessage
} from "../interactionFeedback";
import { formatBytes } from "../ui";
import { retainedItemsPhrase } from "../cleanupScopeWords";

describe("reversible action feedback", () => {
  it("acknowledges both pin states with the affected item", () => {
    expect(pinSuccessMessage("README.md", true)).toBe("README.md pinned for quick access.");
    expect(pinSuccessMessage("README.md", false)).toBe("README.md removed from Pinned.");
  });

  it("keeps pin failures specific to the requested direction", () => {
    expect(pinFailureMessage("README.md", true, new Error("database busy"))).toBe(
      "Couldn't pin README.md: database busy"
    );
    expect(pinFailureMessage("README.md", false, "database busy")).toBe(
      "Couldn't unpin README.md: database busy"
    );
  });

  it("explains that pausing a project folder keeps what was already found", () => {
    expect(scanRootToggleMessage("C:\\Work", true)).toBe("C:\\Work is active again. Future scans include it.");
    expect(scanRootToggleMessage("C:\\Work", false)).toBe(
      "C:\\Work is paused. Future scans skip it, and what Code Hangar already found stays."
    );
  });

  it("names the failed folder action and path", () => {
    expect(scanRootToggleFailureMessage("C:\\Work", false, new Error("scan active"))).toBe(
      "Couldn't pause scanning C:\\Work: scan active"
    );
    expect(scanRootToggleFailureMessage("C:\\Work", true, "busy")).toBe("Couldn't resume scanning C:\\Work: busy");
  });

  it("drops help from a control that disappeared after an action", () => {
    expect(postActionHoverHelp(true, undefined)).toBeNull();
    expect(postActionHoverHelp(true, "  ")).toBeNull();
  });

  it("refreshes pointer help from the control now underneath and clears keyboard clicks", () => {
    expect(postActionHoverHelp(true, "Open the inventory overview.")).toBe("Open the inventory overview.");
    expect(postActionHoverHelp(false, "Brand navigation")).toBeNull();
  });

  it("distinguishes the move, the space still used in the recovery folder and the separate backup", () => {
    const message = mutationMoveCompletionMessage({
      operationId: 42,
      entries: [],
      spaceRecovered: 1_572_864,
      moved: 3,
      skipped: 1,
      failed: 0,
      removedDirs: 1,
      removedLinks: 2
    });

    expect(message).toContain("Moved 3 files to the recovery folder");
    expect(message).toContain("1 couldn't be moved and is still in the project");
    expect(message).toContain("still use space in the recovery folder until you delete them permanently in Recovery");
    expect(message).toContain("Your backup is kept separately");
    expect(message).toContain(`About ${formatBytes(1_572_864)} left the project's drive`);
    expect(message).toContain("About 1.5 MB left the project's drive");
    expect(message).toContain("not a new measurement of free space");
    expect(message.toLowerCase()).not.toContain("recovered safely");
    expect(message).not.toContain("Finish removing");
  });

  it("a stopped move that also had a file it couldn't move says so, and is still a stop", () => {
    const message = mutationMoveCompletionMessage({
      operationId: 44, entries: [], spaceRecovered: 0, moved: 2, skipped: 0, failed: 1, removedDirs: 0, removedLinks: 0,
      cancelled: true, notReached: 3, returnedToOrigin: 2, returnBlocked: 0, returnFailed: 0
    });
    expect(message).toContain("You stopped the move");
    expect(message).toContain("1 couldn't be moved before you stopped and is still in the project.");
    expect(message).toContain("2 files are back in the project");
    expect(message).not.toContain("Moved 2 files");
  });

  it("a stopped move tells apart files it couldn't move, protected files and files kept in both places", () => {
    const message = mutationMoveCompletionMessage({
      operationId: 45,
      entries: [
        { originalPath: "C:\\p\\a.bin", storedPath: "C:\\h\\a.bin", outcome: "Moved", bytes: 1, spaceRecovered: 0 },
        { originalPath: "C:\\p\\b.bin", storedPath: null, outcome: "Failed", bytes: 0, spaceRecovered: 0, detail: "locked" },
        { originalPath: "C:\\p\\c.bin", storedPath: "C:\\h\\c.bin", outcome: "Moved", bytes: 1, spaceRecovered: 0, detail: "The held copy was verified, but the exact bound original could not be removed" },
        { originalPath: "C:\\p\\.env", storedPath: null, outcome: "SkippedProtected", bytes: 0, spaceRecovered: 0, detail: "protected or sensitive path" }
      ],
      spaceRecovered: 0, moved: 1, skipped: 1, failed: 2, removedDirs: 0, removedLinks: 0,
      cancelled: true, notReached: 0, returnedToOrigin: 1, returnBlocked: 1, returnFailed: 0
    });
    expect(message).toContain("1 couldn't be moved before you stopped and is still in the project.");
    expect(message).toContain("1 was copied to the recovery folder but couldn't be removed from the project, so it is in both places.");
    expect(message).toContain("1 file is protected and stayed in the project, as always.");
    expect(message).not.toContain("occupies the original place");
    expect(message).not.toContain("2 couldn't be moved");
    expect(message).not.toContain("3 couldn't be moved");
  });

  it("says a same-drive move frees nothing yet", () => {
    const message = mutationMoveCompletionMessage({ operationId: 43, entries: [], spaceRecovered: 0, moved: 2, skipped: 0, failed: 0, removedDirs: 0, removedLinks: 0 });
    expect(message).toContain("same drive, so no space is freed there yet");
  });

  it("states the drive consequence of the chosen recovery folder without promising a cross-drive move", () => {
    expect(moveDriveConsequence("C:\\Projects\\A", "C:\\Recovery")).toContain("same drive (C:), so this frees no space yet");
    // A recovery folder on another drive is refused before the confirmation
    // (native QA 2026-09-24), so no wording may promise that a move frees space
    // on the project's drive, whatever the letters say.
    const rule = "Code Hangar moves files only within one drive, so this frees no space yet. Space is freed only when you delete the files permanently in Recovery.";
    expect(moveDriveConsequence("C:\\Projects\\A", "D:\\Recovery")).toBe(rule);
    expect(moveDriveConsequence("\\\\server\\share\\A", "D:\\Recovery")).toBe(rule);
    for (const text of [moveDriveConsequence("C:\\Projects\\A", "D:\\Recovery"), moveDriveConsequence("C:\\Projects\\A", "C:\\Recovery")]) {
      expect(text).not.toMatch(/should be freed|another drive \(/);
    }
  });

  it("builds a move confirmation that says what happens, what stays, what it costs and how to undo it", () => {
    const { message, confirmLabel } = moveConfirmation({
      sourcePath: "C:\\Projects\\A", destination: "C:\\Recovery", backupId: 7,
      fileCount: 120, fileBytes: 4096, retainedCount: 2,
      removal: { name: "A", apps: ["Cursor"], fromApps: true, fromHangar: true }
    });
    expect(message.split("\n")[0]).toBe("Move 120 files to the recovery folder?");
    expect(message).toContain("From: C:\\Projects\\A");
    expect(message).toContain("To: C:\\Recovery");
    expect(message).toContain("Backup: #7");
    expect(message).toContain("2 shared or excluded items stay where they are, so the project folder stays too.");
    expect(message).toContain("Nothing is deleted, and you can restore everything from Recovery.");
    expect(message).toContain("frees no space yet");
    expect(message).toContain("A is then also removed from Cursor and Code Hangar. Otherwise it stays listed.");
    expect(confirmLabel).toBe("Move 120 files");
    // What stays, by kind, from the check's counts: node_modules isn't "shared" (live QA, 25 Sep 2026).
    const scope = { fileCount: 2, fileBytes: 38, protectedFileCount: 0, protectedFileBytes: 0, retainedCount: 1, retainedPaths: ["node_modules"], unlistedFolderCount: 1, unlistedFolderPaths: ["node_modules"], linkCount: 0 };
    const kept = moveConfirmation({
      sourcePath: "C:\\Projects\\A", destination: "D:\\Recovery", backupId: 7,
      fileCount: 2, fileBytes: 38, retainedCount: 1, retainedWords: retainedItemsPhrase(scope)
    }).message;
    expect(kept).toContain("1 folder kept as one item stays where it is, so the project folder stays too.");
    expect(kept).not.toContain("shared or excluded");
  });

  it("warns plainly before a backup copies private files, and names the links separately", () => {
    const privateOnly = backupDisclosure([".env", "id_rsa"], []);
    expect(privateOnly.message).toContain("This backup will include 2 files that are private or protected");
    expect(privateOnly.message).toContain("Anyone who can open the backup folder can read them");
    expect(privateOnly.message).toContain("Nothing is moved or deleted in this step.");
    expect(privateOnly.message).not.toMatch(/[A-Z]{4,}/);
    expect(privateOnly.confirmLabel).toBe("Include them and back up");
    const many = backupDisclosure(Array.from({ length: 10 }, (_, index) => `secret-${index}.env`), ["link"]);
    expect(many.message).toContain("…and 2 more");
    expect(many.message).toContain("It never follows them, but they may stop the move later");
    expect(backupDisclosure([], ["link"]).acknowledgeLabel).toBe("I understand these links may stop the move later.");
  });
});

describe("interrupted Review & clean delete at start-up", () => {
  it("offers a check and a later decision, never an undo", async () => {
    const { INTERRUPTED_DELETE_LATER } = await import("../interactionFeedback");
    const { interruptedDeleteNotice } = await import("../interruptedDeleteWords");
    for (const kind of ["delete_after_backup", "delete_no_backup", "recycle"] as const) {
      const notice = interruptedDeleteNotice(kind, "Demo", { done: 1, total: 2 });
      expect(notice.laterLabel).toBe("Decide later");
      expect(`${notice.title} ${notice.body} ${notice.checkLabel}`.toLowerCase()).not.toMatch(/undid|undo|resume|finish the delete/);
    }
    expect(interruptedDeleteNotice("delete_no_backup", "Demo", { done: 1, total: 2 }).body).not.toContain("backup");
    expect(interruptedDeleteNotice("delete_after_backup", "Demo").body).toContain("(your backup has them)");
    expect(INTERRUPTED_DELETE_LATER).toContain("stay off until you decide");
  });
});
