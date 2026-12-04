import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import type { StandaloneApi } from "../standalone/standaloneApi";
import { StandaloneAddToProjectsDialog, viewerBroadFolderBody, viewerFolderContains, viewerSuggestionBody } from "../views/StandaloneAddToProjectsDialog";
import {
  StandalonePreviousVersions,
  VIEWER_VERSION_DELETE_QUESTION,
  viewerOldCopiesEmpty,
  viewerOldCopiesWhere,
  viewerOldCopyPutBackQuestion,
  viewerPutBackQuestion,
  viewerVersionLabel
} from "../views/StandalonePreviousVersions";
import {
  VIEWER_VERSIONS_CARD_TITLE,
  ViewerVersionsCard,
  viewerInterruptedLine,
  viewerVersionsCardLine,
  viewerVersionsDeleteAllQuestion
} from "../views/ViewerVersionsCard";

function decode(html: string): string {
  return html.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}

// A fake whose every command fails loudly: these renders must not call the backend.
const noBackend = new Proxy({}, { get: () => () => { throw new Error("no backend call expected"); } }) as unknown as StandaloneApi;

describe("Viewer previous versions", () => {
  const common = {
    path: "C:\\notes\\todo.md", name: "todo.md", revision: 0,
    requestConfirm: vi.fn(async () => true), onRestored: vi.fn(), setStatusText: vi.fn(), api: noBackend
  };

  it("names each copy and asks before putting one back or deleting it", () => {
    expect(viewerVersionLabel("before_edit")).toBe("Before a text edit");
    expect(viewerVersionLabel("before_put_back")).toBe("Before putting back an earlier version");
    expect(viewerOldCopyPutBackQuestion("todo.old.md", "todo.md")).toBe("Put the text of todo.old.md back into todo.md? The text todo.md has now is kept as a new old copy first.");
    expect(viewerPutBackQuestion("todo.md")).toBe("Put back this version of todo.md? The text todo.md has now is kept as a new old copy first.");
    expect(VIEWER_VERSION_DELETE_QUESTION).toBe("Delete this previous version? It can't be brought back.");
  });

  it("lists the old copies next to the file, says where they are, and offers no delete for them", () => {
    const html = decode(renderToStaticMarkup(createElement(StandalonePreviousVersions, {
      ...common, canPutBack: true, initialVersions: [],
      initialOldCopies: [
        { depth: 1, name: "todo.old.md", path: "C:\\notes\\todo.old.md", bytes: 2048, modifiedAt: "2026-09-25T10:00:00Z", blake3: "h1" },
        { depth: 2, name: "todo.old.old.md", path: "C:\\notes\\todo.old.old.md", bytes: 1024, modifiedAt: "2026-09-24T10:00:00Z", blake3: "h2" }
      ]
    })));
    expect(html).toContain("Previous versions");
    expect(html).toContain("todo.old.md");
    expect(html).toContain("todo.old.old.md");
    expect(html).toContain("Newest old copy");
    expect(html).toContain(viewerOldCopiesWhere("todo.md", "C:\\notes"));
    expect(html).toContain("todo.old.md is the newest, todo.old.old.md the one before, and so on.");
    expect(html.match(/> Compare<\/button>/g)).toHaveLength(2);
    expect(html.match(/> Put back<\/button>/g)).toHaveLength(2);
    // They're the person's files: only File Explorer deletes them.
    expect(html).not.toMatch(/> Delete<\/button>/);
  });

  it("lists versions an older Code Hangar kept with Compare, Put back and Delete", () => {
    const html = decode(renderToStaticMarkup(createElement(StandalonePreviousVersions, {
      ...common, canPutBack: true, initialOldCopies: [],
      initialVersions: [
        { id: "v2", createdAt: "2026-09-25T10:00:00Z", bytes: 2048, reason: "before_put_back" },
        { id: "v1", createdAt: "2026-09-24T10:00:00Z", bytes: 1024, reason: "before_edit" }
      ]
    })));
    expect(html).toContain("by an older version of Code Hangar");
    expect(html).toContain("Before putting back an earlier version");
    expect(html).toContain("Before a text edit");
    expect(html.match(/> Compare<\/button>/g)).toHaveLength(2);
    expect(html.match(/> Put back<\/button>/g)).toHaveLength(2);
    expect(html.match(/> Delete<\/button>/g)).toHaveLength(2);
  });

  it("says so when there are none, and keeps Put back off until editing is on", () => {
    const empty = decode(renderToStaticMarkup(createElement(StandalonePreviousVersions, {
      ...common, canPutBack: false, initialVersions: [], initialOldCopies: []
    })));
    expect(empty).toContain(viewerOldCopiesEmpty("todo.md"));
    expect(empty).toContain("Each save keeps the text from before as an old copy, like todo.old.md.");
    const locked = decode(renderToStaticMarkup(createElement(StandalonePreviousVersions, {
      ...common, canPutBack: false, putBackBlockedReason: "Save or discard your changes first.", initialVersions: [],
      initialOldCopies: [{ depth: 1, name: "todo.old.md", path: "C:\\notes\\todo.old.md", bytes: 10, blake3: "h1" }]
    })));
    expect(locked).toMatch(/<button[^>]*disabled=""[^>]*data-help="Save or discard your changes first\."[^>]*>.*Put back<\/button>/);
    // A copy too long to edit can't be compared or put back.
    const tooLong = decode(renderToStaticMarkup(createElement(StandalonePreviousVersions, {
      ...common, canPutBack: true, initialVersions: [],
      initialOldCopies: [{ depth: 1, name: "todo.old.md", path: "C:\\notes\\todo.old.md", bytes: 3 * 1024 * 1024, blake3: null }]
    })));
    expect(tooLong.match(/disabled=""[^>]*data-help="This copy is longer than Code Hangar can edit here \(2 MB\)\."/g)).toHaveLength(2);
  });
});

describe("Settings card for Viewer versions", () => {
  it("shows what is kept, the interrupted saves and Delete all", () => {
    const html = decode(renderToStaticMarkup(createElement(ViewerVersionsCard, {
      api: noBackend,
      initialSummary: { files: 2, versions: 5, bytes: 4096, interrupted: [{ path: "C:\\notes\\todo.md", versionId: "v9" }] }
    })));
    expect(html).toContain(VIEWER_VERSIONS_CARD_TITLE);
    expect(html).toContain("2 files · 5 versions · ");
    expect(html).toContain("Kept in Code Hangar's data folder by an older version of Code Hangar, so you can undo edits made in Viewer. Saves now keep the text from before as an old copy instead (like notas.old.md).");
    expect(html).not.toContain("Up to 20 per file");
    expect(html).toContain("A save didn't finish: todo.md. Open it in Viewer to check it.");
    expect(html).toContain("Delete all");
  });

  it("opens Delete all's confirmation on Cancel, as a labelled group, never on Delete all (UI-7)", () => {
    const html = renderToStaticMarkup(createElement(ViewerVersionsCard, {
      api: noBackend,
      initialSummary: { files: 2, versions: 5, bytes: 4096, interrupted: [] },
      initialSettings: null,
      initialConfirming: true
    }));
    expect(html).toContain('role="group"');
    expect(html).toContain('aria-label="Delete all previous versions"');
    expect(html).toMatch(/aria-describedby="([^"]+)"[\s\S]*<p id="\1">/);
    expect(html).not.toContain("alertdialog");
    expect(html).toMatch(/<button type="button" autofocus=""[^>]*>Cancel<\/button>/);
    expect(html.match(/autofocus=""/g)).toHaveLength(1);
  });

  it("is hidden when nothing is kept, and phrases its counts and question plainly", () => {
    expect(renderToStaticMarkup(createElement(ViewerVersionsCard, { api: noBackend, initialSummary: { files: 0, versions: 0, bytes: 0, interrupted: [] } }))).toBe("");
    expect(renderToStaticMarkup(createElement(ViewerVersionsCard, { api: noBackend, initialSummary: null }))).toBe("");
    expect(viewerVersionsCardLine({ files: 1, versions: 1, bytes: 10 })).toMatch(/^1 file · 1 version · /);
    expect(viewerVersionsDeleteAllQuestion(12)).toBe("Delete all 12 previous versions of files you edited in Viewer? This can't be undone. The files themselves stay as they are.");
    expect(viewerInterruptedLine("D:\\x\\plan.md")).toBe("A save didn't finish: plan.md. Open it in Viewer to check it.");
  });

  it("shows only the unfinished save when nothing else is kept there", () => {
    const html = decode(renderToStaticMarkup(createElement(ViewerVersionsCard, {
      api: noBackend,
      initialSummary: { files: 1, versions: 0, bytes: 0, interrupted: [{ path: "C:\\notes\\todo.md" }] }
    })));
    expect(html).toContain("A save didn't finish: todo.md. Open it in Viewer to check it.");
    expect(html).not.toContain("0 versions");
    expect(html).not.toContain("Delete all");
  });

  it("is mounted in Settings › Project folders", async () => {
    // @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
    const { readFileSync } = await import("node:fs");
    const settings = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8") as string;
    expect(settings).toContain('import { ViewerVersionsCard } from "./ViewerVersionsCard";');
    expect(settings.indexOf("<ViewerVersionsCard />")).toBeGreaterThan(settings.indexOf("<KeptNotesCard"));
  });
});

describe("Add its folder to my projects (G3)", () => {
  it("suggests the nearest project folder, or explains a broad one", () => {
    const suggested = decode(renderToStaticMarkup(createElement(StandaloneAddToProjectsDialog, {
      path: "C:\\work\\app\\docs\\notes.md", onCancel: vi.fn(), onAdd: vi.fn(), api: noBackend,
      initialSuggestion: { suggestedRoot: "C:\\work\\app", knownProjectRoot: null, broadFolder: null }
    })));
    expect(suggested).toContain("Add a folder to your projects");
    expect(suggested).toContain(viewerSuggestionBody("C:\\work\\app"));
    expect(suggested).toContain("Add app");
    expect(suggested).toContain("Choose another folder…");
    const broad = decode(renderToStaticMarkup(createElement(StandaloneAddToProjectsDialog, {
      path: "C:\\Users\\me\\Downloads\\notes.md", onCancel: vi.fn(), onAdd: vi.fn(), api: noBackend,
      initialSuggestion: { suggestedRoot: null, knownProjectRoot: null, broadFolder: "C:\\Users\\me\\Downloads" }
    })));
    expect(broad).toContain(viewerBroadFolderBody("C:\\Users\\me\\Downloads\\notes.md", "C:\\Users\\me\\Downloads"));
    expect(broad).toContain("notes.md sits directly in C:\\Users\\me\\Downloads, which holds too many unrelated files to add as one project.");
    expect(broad).not.toMatch(/>\s*<svg[^>]*>.*?Add Downloads/);
  });

  it("accepts only a chosen folder that contains what was opened", () => {
    expect(viewerFolderContains("C:\\work\\app", "C:\\work\\app\\docs\\notes.md")).toBe(true);
    expect(viewerFolderContains("c:/WORK/app/", "C:\\work\\app")).toBe(true);
    expect(viewerFolderContains("C:\\work\\ap", "C:\\work\\app\\notes.md")).toBe(false);
    expect(viewerFolderContains("D:\\other", "C:\\work\\app\\notes.md")).toBe(false);
  });
});
