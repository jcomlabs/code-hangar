import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import {
  effectiveListRemovalChoice,
  listRemovalAcknowledgement,
  notesAndCommentsCount,
  offersNotesChoice,
  removedNotesIntro,
  removedReviewLine
} from "../removalChoiceWords";
import { listRemovalOutcomeNote, type RemovalNotesState } from "../removeProjectDialog";
import { fixtureApi } from "../fixtures";
import type { ProjectRemovalSummary, ProjectSummary } from "../types";
import { RemoveFromListDialog } from "../views/RemoveFromListDialog";
import { RemovedNotesChoice } from "../views/RemovedNotesChoice";
import { RemoveProjectDialog, removeProjectNotesBlockReason } from "../views/RemoveProjectDialog";

vi.mock("../useDialogFocusTrap", () => ({
  useDialogFocusTrap: () => ({ dialogRef: { current: null }, onDialogKeyDown: () => undefined })
}));

// Static rendering never runs the count, so a test can hand the dialog a finished count.
const countedNotes = vi.hoisted(() => ({ state: null as null | { status: "ready"; summary: { notesAndComments: number; reviewHistory: boolean; exampleProject: boolean } } }));
vi.mock("../views/RemovedNotesChoice", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../views/RemovedNotesChoice")>();
  return {
    ...actual,
    useRemovalNotesState: (load: Parameters<typeof actual.useRemovalNotesState>[0]) => countedNotes.state ?? actual.useRemovalNotesState(load)
  };
});

const noop = () => undefined;
const ready = (notesAndComments: number, reviewHistory = false, exampleProject = false): RemovalNotesState => ({
  status: "ready",
  summary: { notesAndComments, reviewHistory, exampleProject }
});

function controlsHaveHoverHelp(html: string) {
  for (const control of html.matchAll(/<(button|input)\b[^>]*>/g)) {
    const before = html.slice(0, control.index);
    const labelStart = before.lastIndexOf("<label");
    const labelEnd = before.lastIndexOf("</label>");
    const inherited = labelStart > labelEnd ? before.slice(labelStart).match(/^<label\b[^>]*>/)?.[0] ?? "" : "";
    expect(`${control[0]}${inherited}`, control[0]).toMatch(/data-help="[^"]{20,}"/);
  }
}

describe("notes and comments when a project leaves Code Hangar's list", () => {
  it("counts them in plain words", () => {
    expect(notesAndCommentsCount(1)).toBe("1 note or comment");
    expect(notesAndCommentsCount(3)).toBe("3 notes and comments");
    expect(removedNotesIntro(ready(0))).toBe("It has no notes or comments.");
    expect(removedNotesIntro(ready(3))).toBe("It has 3 notes and comments. Keep them or delete them:");
    expect(removedNotesIntro({ status: "loading" })).toContain("Counting");
    expect(removedNotesIntro({ status: "failed" })).toContain("couldn't count");
  });

  it("names comments that can't be kept and asks the person to acknowledge they are erased even with Keep", () => {
    const withLost = (kept: number, lost: number, reviewHistory = false): RemovalNotesState => ({
      status: "ready",
      summary: { notesAndComments: kept, reviewHistory, exampleProject: false, unkeepableNotes: lost }
    });
    // Never "It has no notes or comments." while some are about to be erased.
    expect(removedNotesIntro(withLost(0, 1))).toBe("It has 1 comment on a file outside its folder. It's erased with it, because it has no place to come back to.");
    expect(offersNotesChoice(withLost(0, 2))).toBe(false);
    expect(removedNotesIntro(withLost(3, 2))).toBe("It has 3 notes and comments, plus 2 comments on files outside its folder that can't be kept. Keep them or delete them:");
    expect(listRemovalAcknowledgement(withLost(0, 1), true)).toBe("I understand 1 comment on a file outside its folder will be erased for good. Its folder and files stay on my PC.");
    expect(listRemovalAcknowledgement(withLost(3, 2, true), true)).toBe("I understand 2 comments on files outside its folder, its review marks and what was saved from earlier reviews will be erased for good. Its folder and files stay on my PC.");
    // Delete already erases every note, and says so in the usual sentence.
    expect(listRemovalAcknowledgement(withLost(3, 2), false)).toBe("I understand its notes and comments will be erased for good. Its folder and files stay on my PC.");
    // The status line after the removal never claims the erased comments were kept.
    expect(effectiveListRemovalChoice(withLost(3, 1), true)).toEqual({ keepNotes: true, notesCount: 3, unkeepableCount: 1 });
    expect(listRemovalOutcomeNote(effectiveListRemovalChoice(withLost(3, 1), true))).toBe(" Your notes and comments on it are kept. They come back if you add this folder again. 1 comment on a file outside its folder was erased.");
    expect(listRemovalOutcomeNote(effectiveListRemovalChoice(withLost(0, 2), true))).toBe(" 2 comments on files outside its folder were erased.");
    expect(listRemovalOutcomeNote(effectiveListRemovalChoice(withLost(3, 2), false))).toBe(" Its notes and comments were deleted.");
  });

  it("offers keep or delete only when there is something that can come back", () => {
    expect(offersNotesChoice(ready(2))).toBe(true);
    expect(offersNotesChoice(ready(0))).toBe(false);
    expect(offersNotesChoice({ status: "loading" })).toBe(false);
    // An unknown count still lets the person choose: never assume none exist.
    expect(offersNotesChoice({ status: "failed" })).toBe(true);
    // An example project can't be added again, so keeping would only hide them.
    expect(offersNotesChoice(ready(2, false, true))).toBe(false);
    expect(removedNotesIntro(ready(2, false, true))).toContain("an example project can't be added again");
    expect(effectiveListRemovalChoice(ready(2, false, true), true)).toEqual({ keepNotes: false, notesCount: 2 });
  });

  it("sends the person's choice, and keeps by default when there is nothing to choose", () => {
    expect(effectiveListRemovalChoice(ready(3), true)).toEqual({ keepNotes: true, notesCount: 3 });
    expect(effectiveListRemovalChoice(ready(3), false)).toEqual({ keepNotes: false, notesCount: 3 });
    expect(effectiveListRemovalChoice(ready(0), false)).toEqual({ keepNotes: true, notesCount: 0 });
    expect(effectiveListRemovalChoice({ status: "failed" }, false)).toEqual({ keepNotes: false, notesCount: null });
  });

  it("asks the person to accept anything erased for good, and nothing else", () => {
    // Kept notes and no review marks: nothing is erased for good, no checkbox.
    expect(listRemovalAcknowledgement(ready(3), true)).toBeNull();
    expect(listRemovalAcknowledgement(ready(0), false)).toBeNull();
    expect(listRemovalAcknowledgement({ status: "loading" }, false)).toBeNull();
    expect(listRemovalAcknowledgement(ready(3), false)).toBe("I understand its notes and comments will be erased for good. Its folder and files stay on my PC.");
    // Review marks can't be kept, whatever the notes choice.
    expect(listRemovalAcknowledgement(ready(3, true), true)).toBe("I understand its review marks and what was saved from earlier reviews will be erased for good. Its folder and files stay on my PC.");
    expect(listRemovalAcknowledgement(ready(3, true), false)).toContain("its notes and comments, review marks and what was saved from earlier reviews will be erased for good");
    // Unknown counts are treated as a possible loss.
    expect(listRemovalAcknowledgement({ status: "failed" }, true)).toContain("review marks");
    // When the files also move to a recovery folder, the files promise is not made.
    expect(listRemovalAcknowledgement(ready(3), false, { filesStay: false })).toBe("I understand its notes and comments will be erased for good.");
    expect(removedReviewLine(ready(1, true))).toBe("Either way, its review marks and what was saved from earlier reviews are erased.");
    expect(removedReviewLine(ready(1))).toBeNull();
  });

  it("reports what happened to the notes after the removal", () => {
    expect(listRemovalOutcomeNote({ keepNotes: true, notesCount: 2 })).toBe(" Your notes and comments on it are kept. They come back if you add this folder again.");
    expect(listRemovalOutcomeNote({ keepNotes: false, notesCount: 2 })).toBe(" Its notes and comments were deleted.");
    expect(listRemovalOutcomeNote({ keepNotes: false, notesCount: 0 })).toBe("");
    expect(listRemovalOutcomeNote(undefined)).toBe("");
  });
});

describe("the Remove from Code Hangar dialog", () => {
  it("offers Keep them (selected) and Delete them, with the files promise and hover help", () => {
    const html = renderToStaticMarkup(createElement(RemovedNotesChoice, { state: ready(3, true), keepNotes: true, onChange: noop }));
    expect(html).toContain("Your notes and comments");
    expect(html).toContain("It has 3 notes and comments.");
    expect(html).toContain("Keep them");
    expect(html).toContain("They come back if you add this same folder again.");
    expect(html).toContain("Delete them");
    expect(html).toContain("Erased for good. Code Hangar can&#x27;t bring them back.");
    const keep = html.match(/<input[^>]*value="keep"[^>]*>/)?.[0] ?? "";
    const remove = html.match(/<input[^>]*value="delete"[^>]*>/)?.[0] ?? "";
    expect(keep).toContain('type="radio"');
    expect(keep).toContain('checked=""');
    expect(remove).toContain('type="radio"');
    expect(remove).not.toContain("checked");
    expect(html).toContain("Either way, its review marks and what was saved from earlier reviews are erased.");
    controlsHaveHoverHelp(html);
  });

  it("waits for the count before it can remove, and never touches files", () => {
    const html = renderToStaticMarkup(createElement(RemoveFromListDialog, {
      message: "Remove Demo from Code Hangar?\n\nIts folder and files stay on your PC.",
      loadSummary: () => new Promise<ProjectRemovalSummary>(() => undefined),
      onCancel: noop,
      onConfirm: noop
    }));
    expect(html).toContain("Remove Demo from Code Hangar?");
    expect(html).toContain("Counting your notes and comments on it…");
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*>Remove from Code Hangar<\/button>/);
    expect(html).toContain("Cancel");
    expect(html).not.toContain("danger-button");
    controlsHaveHoverHelp(html);
  });

  it("removes straight away when there is nothing to count", () => {
    const html = renderToStaticMarkup(createElement(RemoveFromListDialog, {
      message: "Remove C:\\Work\\App from Code Hangar?\n\nThe folder and its files stay on your PC.",
      loadSummary: null,
      onCancel: noop,
      onConfirm: noop
    }));
    expect(html).toContain("It has no notes or comments.");
    expect(html).not.toContain('type="radio"');
    expect(html).not.toContain('type="checkbox"');
    expect(html).not.toMatch(/<button[^>]*disabled=""[^>]*>Remove from Code Hangar<\/button>/);
  });

  it("shows the same choice in Remove… when Remove from Code Hangar is ticked", () => {
    const project: ProjectSummary = { id: 17, name: "Example", path: "C:\\synthetic\\Example", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" };
    const html = renderToStaticMarkup(createElement(RemoveProjectDialog, {
      project,
      loadNotesSummary: () => new Promise<ProjectRemovalSummary>(() => undefined),
      onCancel: noop,
      onConfirm: noop
    }));
    expect(html).toContain("Your notes and comments");
    expect(html).toContain("Counting your notes and comments on it…");
    controlsHaveHoverHelp(html);
  });

  it("in Remove…, names what is erased for good in its own checkbox, as the simple dialog does", () => {
    const project: ProjectSummary = { id: 17, name: "Example", path: "C:/synthetic/Example", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" };
    countedNotes.state = { status: "ready", summary: { notesAndComments: 3, reviewHistory: true, exampleProject: true } };
    try {
      // An example project can't keep its notes, so Delete is the only outcome here.
      const html = renderToStaticMarkup(createElement(RemoveProjectDialog, { project, loadNotesSummary: () => new Promise<ProjectRemovalSummary>(() => undefined), onCancel: noop, onConfirm: noop }));
      expect(html).toContain("I understand its notes and comments, review marks and what was saved from earlier reviews will be erased for good. Its folder and files stay on my PC.");
      expect(html).toMatch(/<label class="confirm-action-acknowledge" data-help="[^"]{20,}"><input type="checkbox"(?![^>]*checked)[^>]*\/>/);
      expect(html).toMatch(/<button[^>]*disabled=""[^>]*>Remove from Code Hangar<\/button>/);
      controlsHaveHoverHelp(html);

      countedNotes.state = { status: "ready", summary: { notesAndComments: 3, reviewHistory: false, exampleProject: false } };
      const kept = renderToStaticMarkup(createElement(RemoveProjectDialog, { project, loadNotesSummary: () => new Promise<ProjectRemovalSummary>(() => undefined), onCancel: noop, onConfirm: noop }));
      // Keep them is selected and nothing else is erased: no loss checkbox.
      expect(kept).not.toContain("confirm-action-acknowledge");
    } finally {
      countedNotes.state = null;
    }
  });

  it("in Remove…, waits for the count and for the named tick, after the existing checks", () => {
    const loss = listRemovalAcknowledgement(ready(3, true), false);
    expect(removeProjectNotesBlockReason(true, { status: "loading" }, null, false)).toContain("counting your notes and comments");
    expect(removeProjectNotesBlockReason(true, ready(3, true), loss, false)).toBe("Tick the box that names what is erased for good.");
    expect(removeProjectNotesBlockReason(true, ready(3, true), loss, true)).toBeNull();
    expect(removeProjectNotesBlockReason(true, ready(3), null, false)).toBeNull();
    // Not leaving Code Hangar's list: nothing about notes is erased.
    expect(removeProjectNotesBlockReason(false, ready(3, true), null, false)).toBeNull();
  });
});

describe("browser demo data", () => {
  it("counts a project's notes and deletes them only when asked", async () => {
    const [project] = await fixtureApi.projectsList();
    const before = await fixtureApi.projectRemovalSummary(project.id);
    expect(before.exampleProject).toBe(project.source === "fixture");
    expect(before.reviewHistory).toBe(false);
    const missing = await fixtureApi.projectRemovalSummary(987_654);
    expect(missing).toEqual({ notesAndComments: 0, reviewHistory: false, exampleProject: true });
  });
});
