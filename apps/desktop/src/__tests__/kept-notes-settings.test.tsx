// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { api } from "../api";
import { fixtureApi } from "../fixtures";
import type { KeptNote } from "../types";
import {
  KEPT_NOTES_ADD_HELP,
  KEPT_NOTES_INTRO,
  KEPT_NOTES_TITLE,
  KeptNotesCard,
  KeptNotesPanel,
  groupKeptNotes,
  keptNoteItemLabel,
  keptNotesDeletedMessage,
  keptNotesReasonText,
  type KeptNotesConfirm
} from "../views/KeptNotesCard";

const apiSource = readFileSync(new URL("../api.ts", import.meta.url), "utf8") as string;
const settings = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8") as string;
const card = readFileSync(new URL("../views/KeptNotesCard.tsx", import.meta.url), "utf8") as string;
const mainRs = readFileSync(new URL("../../src-tauri/src/main.rs", import.meta.url), "utf8") as string;

function note(overrides: Partial<KeptNote>): KeptNote {
  return {
    kind: "comment",
    id: 1,
    folderKey: "c:/work/app",
    folder: "C:\\Work\\App",
    itemPath: "README.md",
    preview: "Rewrite the intro",
    truncated: false,
    lineStart: null,
    lineEnd: null,
    createdAt: "2026-09-20T10:00:00Z",
    keptAt: "2026-09-21T10:00:00Z",
    reason: "folderNotAdded",
    ...overrides
  };
}

function panelHtml(notes: KeptNote[], confirm: KeptNotesConfirm = null, acknowledged = false, withAdd = true) {
  return renderToStaticMarkup(createElement(KeptNotesPanel, {
    notes,
    confirm,
    acknowledged,
    busy: false,
    message: null,
    onAddProjects: withAdd ? () => undefined : undefined,
    onAskDelete: () => undefined,
    onCancelDelete: () => undefined,
    onAcknowledge: () => undefined,
    onDelete: () => undefined
  }));
}

function buttonHelps(html: string) {
  return (html.match(/<button\b[^>]*>/g) ?? []).map((tag) => /data-help="([^"]*)"/.exec(tag)?.[1] ?? "");
}

describe("Kept notes from removed projects: what the list says", () => {
  it("groups the notes by folder, keeping the backend's order", () => {
    const groups = groupKeptNotes([
      note({ id: 1 }),
      note({ id: 2, folderKey: "c:/work/other", folder: "C:\\Work\\Other", reason: "itemNotInList" }),
      note({ id: 3, kind: "codeNote", itemPath: "src/main.rs" })
    ]);
    expect(groups.map((group) => group.folder)).toEqual(["C:\\Work\\App", "C:\\Work\\Other"]);
    expect(groups[0].notes.map((item) => item.id)).toEqual([1, 3]);
    expect(groups[1].reason).toBe("itemNotInList");
  });

  it("names what each note was on in plain words", () => {
    expect(keptNoteItemLabel(note({ itemPath: "" }))).toBe("Comment on the project");
    expect(keptNoteItemLabel(note({}))).toBe("Comment on README.md");
    expect(keptNoteItemLabel(note({ kind: "codeNote", itemPath: "src/main.rs", lineStart: 3, lineEnd: 5 }))).toBe("Note on src/main.rs, lines 3–5");
    expect(keptNoteItemLabel(note({ kind: "codeNote", itemPath: "src/main.rs", lineStart: 7, lineEnd: 7 }))).toBe("Note on src/main.rs, line 7");
  });

  it("says why the notes wait and what brings them back, never that they were lost", () => {
    expect(keptNotesReasonText("folderNotAdded")).toBe("This folder isn't in your list. Add it again and these notes come back.");
    expect(keptNotesReasonText("itemNotInList")).toContain("comes back if its file appears after a re-scan");
    expect(KEPT_NOTES_INTRO).toContain("Code Hangar never deletes them by itself.");
    for (const text of [KEPT_NOTES_INTRO, keptNotesReasonText("folderNotAdded"), keptNotesReasonText("itemNotInList")]) {
      expect(text).not.toMatch(/orphan|inventory|catalog|database|index/i);
    }
  });

  it("reports what a delete really did", () => {
    expect(keptNotesDeletedMessage(1, 1)).toBe("1 kept note deleted. Your files and your other notes didn't change.");
    expect(keptNotesDeletedMessage(3, 3)).toBe("3 kept notes deleted. Your files and your other notes didn't change.");
    // Already back on its file, or deleted elsewhere: never claim a deletion.
    expect(keptNotesDeletedMessage(1, 0)).toBe("That note had already come back or been deleted. Nothing else changed.");
    expect(keptNotesDeletedMessage(2, 0)).toBe("Those notes had already come back or been deleted. Nothing else changed.");
    expect(keptNotesDeletedMessage(2, 0)).not.toContain("kept notes deleted");
  });

  it("shows the folder, the note as plain escaped text and a Delete for each note", () => {
    const html = panelHtml([
      note({ id: 1, preview: "<b>Bold</b> & <script>alert(1)</script>", truncated: true }),
      note({ id: 2, kind: "codeNote", itemPath: "src/main.rs", lineStart: 1, lineEnd: 2, preview: "Entry point" })
    ]);
    expect(html).toContain(`<h3>${KEPT_NOTES_TITLE}</h3>`);
    expect(html).toContain("C:\\Work\\App");
    expect(html).toContain("&lt;b&gt;Bold&lt;/b&gt; &amp; &lt;script&gt;alert(1)&lt;/script&gt;…");
    expect(html).not.toContain("<script>");
    expect(html).not.toContain("<b>Bold");
    expect(html).toContain("Comment on README.md");
    expect(html).toContain("Note on src/main.rs, lines 1–2");
    expect(html.match(/>Delete…<\/button>/g)).toHaveLength(2);
    expect(html).toContain("Delete all 2 notes…</button>");
    expect(html).toContain("Add projects…</button>");
    expect(html).toContain(KEPT_NOTES_ADD_HELP);
    for (const help of buttonHelps(html)) expect(help.length).toBeGreaterThanOrEqual(20);
    const cardHelp = /class="dashboard-card settings-kept-notes-card" data-help="([^"]*)"/.exec(html)?.[1] ?? "";
    expect(cardHelp.length).toBeGreaterThanOrEqual(20);
  });

  it("offers Add projects… only while the folder isn't in the list, and no folder delete for a single note", () => {
    const back = panelHtml([note({ reason: "itemNotInList" })]);
    expect(back).not.toContain("Add projects…");
    expect(back).not.toContain("Delete all");
    expect(back).toContain("This folder is back in your list");
    expect(panelHtml([note({})], null, false, false)).not.toContain("Add projects…");
  });

  it("asks before deleting, and the delete button waits for the named tick", () => {
    const asking = panelHtml([note({ id: 7 })], { scope: "note", kind: "comment", id: 7 });
    expect(asking).toContain("Erased for good. Code Hangar can&#x27;t bring it back. Your files don&#x27;t change.");
    expect(asking).toContain("Delete this note for good");
    expect(asking).toMatch(/<button[^>]*disabled=""[^>]*>Delete note<\/button>/);
    expect(asking).toContain(">Cancel</button>");
    expect(asking).not.toContain(">Delete…</button>");
    const ticked = panelHtml([note({ id: 7 })], { scope: "note", kind: "comment", id: 7 }, true);
    expect(ticked).not.toMatch(/<button[^>]*disabled=""[^>]*>Delete note<\/button>/);

    const folder = panelHtml([note({ id: 1 }), note({ id: 2 }), note({ id: 3 })], { scope: "folder", folderKey: "c:/work/app" }, true);
    expect(folder).toContain("Delete these 3 notes for good");
    expect(folder).toContain(">Delete 3 notes</button>");
    // While one confirmation is open, the other delete buttons wait.
    expect(folder.match(/<button[^>]*disabled=""[^>]*>Delete…<\/button>/g)).toHaveLength(3);
    for (const help of buttonHelps(folder)) expect(help.length).toBeGreaterThanOrEqual(20);
  });

  it("shows nothing until the backend lists a waiting note", () => {
    expect(renderToStaticMarkup(createElement(KeptNotesCard, {}))).toBe("");
  });
});

describe("Kept notes from removed projects: the contract with the backend", () => {
  it("uses the commands main.rs registers in every edition", () => {
    expect(apiSource).toContain('optionalCommand<KeptNote[]>("kept_notes_waiting", undefined, () => fixtureApi.keptNotesWaiting())');
    expect(apiSource).toContain('call<number>("kept_note_delete", { kind, id }');
    expect(apiSource).toContain('call<number>("kept_notes_delete_folder", { folderKey }');
    expect(mainRs).toContain("fn kept_notes_waiting(");
    expect(mainRs).toContain("fn kept_note_delete(");
    expect(mainRs).toContain("fn kept_notes_delete_folder(");
    expect(mainRs.match(/^\s+kept_notes_waiting,$/gm)).toHaveLength(3);
    expect(mainRs.match(/^\s+kept_note_delete,$/gm)).toHaveLength(3);
    expect(mainRs.match(/^\s+kept_notes_delete_folder,$/gm)).toHaveLength(3);
  });

  it("lives on Settings › Project folders, before Start over, and never renders note text as HTML", () => {
    const kept = settings.indexOf("<KeptNotesCard");
    const startOver = settings.indexOf('className="dashboard-card settings-reset-card settings-start-over-card"');
    expect(kept).toBeGreaterThan(0);
    expect(startOver).toBeGreaterThan(kept);
    expect(settings).toContain("onAddProjects={onAddProjects}");
    expect(card).not.toContain("dangerouslySetInnerHTML");
    expect(card).not.toContain("renderMarkdown");
  });
});

describe("Kept notes in the browser demo data", () => {
  it("keeps a removed project's notes until the person deletes them, and brings the rest back with the folder", async () => {
    const path = "D:\\Demo\\kept-notes-flow";
    const root = await fixtureApi.rootsAdd(path);
    const project = (await fixtureApi.projectsList()).find((candidate) => candidate.path === path)!;
    await fixtureApi.commentAdd(project.id, "Ship the beta first");
    await fixtureApi.commentAdd(project.id, "Ask about pricing");
    expect((await fixtureApi.projectRemovalSummary(project.id)).notesAndComments).toBe(2);

    await fixtureApi.rootsUnregister(root.id, true);
    const waiting = (await api.keptNotesWaiting()).filter((item) => item.folder === path);
    expect(waiting).toHaveLength(2);
    expect(waiting.every((item) => item.reason === "folderNotAdded" && item.itemPath === "")).toBe(true);
    // Listing changes nothing.
    expect((await api.keptNotesWaiting()).filter((item) => item.folder === path)).toHaveLength(2);

    const pricing = waiting.find((item) => item.preview === "Ask about pricing")!;
    expect(await api.keptNoteDelete(pricing.kind, pricing.id)).toBe(1);
    expect(await api.keptNoteDelete(pricing.kind, pricing.id)).toBe(0);

    await fixtureApi.rootsAdd(path);
    expect((await api.keptNotesWaiting()).filter((item) => item.folder === path)).toHaveLength(0);
    const back = (await fixtureApi.projectsList()).find((candidate) => candidate.path === path)!;
    expect((await fixtureApi.commentsForNode(back.id)).map((comment) => comment.body)).toEqual(["Ship the beta first"]);
  });

  it("deletes every waiting note of one folder, and only that folder", async () => {
    const first = "D:\\Demo\\kept-notes-a";
    const second = "D:\\Demo\\kept-notes-b";
    for (const path of [first, second]) {
      const root = await fixtureApi.rootsAdd(path);
      const project = (await fixtureApi.projectsList()).find((candidate) => candidate.path === path)!;
      await fixtureApi.commentAdd(project.id, `Note one for ${path}`);
      await fixtureApi.commentAdd(project.id, `Note two for ${path}`);
      await fixtureApi.rootsUnregister(root.id, true);
    }
    const firstKey = (await api.keptNotesWaiting()).find((item) => item.folder === first)!.folderKey;
    expect(await api.keptNotesDeleteFolder(firstKey)).toBe(2);
    const left = await api.keptNotesWaiting();
    expect(left.filter((item) => item.folder === first)).toHaveLength(0);
    expect(left.filter((item) => item.folder === second)).toHaveLength(2);
  });
});
