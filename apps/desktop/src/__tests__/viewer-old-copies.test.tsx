// Where Viewer saves keep their old copies , and
// the second Viewer review round: V1 (a draft is never lost to a put back), V7
// (put back binds to the file as shown), V8 (a continued draft keeps its base).
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import type { StandaloneApi } from "../standalone/standaloneApi";
import { viewerContinuedDraftBase, viewerDraftBase } from "../standalone/viewerDocumentRules";
import { VIEWER_COPY } from "../views/StandaloneDocumentView";
import { StandalonePreviousVersions, VIEWER_PUT_BACK_NEEDS_RELOAD, viewerOldCopiesWhere } from "../views/StandalonePreviousVersions";
import { startOverSummary } from "../views/StartOverDialog";
import { VIEWER_OLD_COPY_SETTING, ViewerVersionsCard, viewerOldCopySettingHelp } from "../views/ViewerVersionsCard";

const view = readFileSync(new URL("../views/StandaloneDocumentView.tsx", import.meta.url), "utf8") as string;
const versions = readFileSync(new URL("../views/StandalonePreviousVersions.tsx", import.meta.url), "utf8") as string;
const editApi = readFileSync(new URL("../standalone/standaloneEditApi.ts", import.meta.url), "utf8") as string;

function decode(html: string): string {
  return html.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}

const noBackend = new Proxy({}, { get: () => () => { throw new Error("no backend call expected"); } }) as unknown as StandaloneApi;

function slice(source: string, from: string, to: string): string {
  const start = source.indexOf(from);
  expect(start).toBeGreaterThan(-1);
  const end = source.indexOf(to, start);
  expect(end).toBeGreaterThan(start);
  return source.slice(start, end);
}

describe("old copies live in Code Hangar's folder by default", () => {
  it("says where they are after a save, for either place", () => {
    expect(VIEWER_COPY.saved("notas.old.md")).toContain("in Code Hangar's old copies folder as notas.old.md");
    expect(VIEWER_COPY.saved("notas.old.md", "nextToFile")).toContain("next to the file as notas.old.md");
    expect(VIEWER_COPY.interruptedBody("notas.old.md", "appFolder")).toContain("kept in Code Hangar's old copies folder as notas.old.md");
    expect(VIEWER_COPY.interruptedBody("notas.old.md", "nextToFile")).toContain("kept next to it as notas.old.md");
    expect(VIEWER_COPY.editQuestion("notas.md")).not.toContain("next to it");
  });

  it("lists the copies in Code Hangar's folder with Open the old copies folder, and older copies next to the file apart", () => {
    const html = decode(renderToStaticMarkup(createElement(StandalonePreviousVersions, {
      path: "C:\\notes\\todo.md", name: "todo.md", revision: 0, expectedHash: "shown",
      canPutBack: true, requestConfirm: vi.fn(async () => true), onRestored: vi.fn(), setStatusText: vi.fn(), api: noBackend,
      initialVersions: [],
      initialOldCopies: [
        { depth: 1, name: "todo.old.md", path: "C:\\data\\old-copies\\C\\notes\\todo.old.md", location: "appFolder", folder: "C:\\data\\old-copies\\C\\notes", bytes: 20, blake3: "h1" },
        { depth: 1, name: "todo.old.md", path: "C:\\notes\\todo.old.md", location: "nextToFile", folder: "C:\\notes", bytes: 10, blake3: "h2" }
      ]
    })));
    expect(html).toContain(viewerOldCopiesWhere("todo.md", "C:\\notes", "appFolder"));
    expect(html).toContain("not in yours, so AI tools don't read them as current");
    expect(html).toContain("Open the old copies folder");
    expect(html).toContain(viewerOldCopiesWhere("todo.md", "C:\\notes", "nextToFile"));
    expect(html.match(/> Put back<\/button>/g)).toHaveLength(2);
    // Each Compare and Put back names the chain its copy is in.
    expect(versions).toContain("api.oldCopyCompare(path, copy.depth, copy.blake3 as string, location)");
    expect(versions).toContain("api.oldCopyRestore(path, copy.depth, copy.blake3 as string, expected, location)");
  });

  it("opens the folder through the backend, which works it out from the file's path", () => {
    expect(editApi).toContain('"standalone_old_copies_folder_open", { path }');
    expect(versions).toContain("api.oldCopiesFolderOpen(path)");
  });
});

describe("Settings: Keep the old copy next to the file", () => {
  it("is off by default, warns about AI tools, and says the AI-folder rule next to the switch", () => {
    const html = decode(renderToStaticMarkup(createElement(ViewerVersionsCard, {
      api: noBackend,
      initialSummary: null,
      initialSettings: { keepOldCopyNextToFile: false }
    })));
    expect(html).toContain(VIEWER_OLD_COPY_SETTING.label);
    expect(html).toMatch(/<input type="checkbox"(?![^>]*checked)[^>]*>/);
    expect(html).toContain(VIEWER_OLD_COPY_SETTING.off);
    expect(html).toContain(VIEWER_OLD_COPY_SETTING.warning);
    expect(html).toContain(VIEWER_OLD_COPY_SETTING.aiFolders);
    expect(VIEWER_OLD_COPY_SETTING.warning).toBe("AI tools may read an old copy next to a file as if it were the current text.");
    expect(VIEWER_OLD_COPY_SETTING.aiFolders).toContain(".claude/commands, .cursor/rules");
    expect(VIEWER_OLD_COPY_SETTING.aiFolders).toContain("because a copy there would become a live command or rule");
    expect(viewerOldCopySettingHelp(true)).toContain(VIEWER_OLD_COPY_SETTING.aiFolders);
  });

  it("shows the switch on when it is on, and hides the card in an edition that only reads", () => {
    const on = decode(renderToStaticMarkup(createElement(ViewerVersionsCard, {
      api: noBackend, initialSummary: null, initialSettings: { keepOldCopyNextToFile: true }
    })));
    expect(on).toMatch(/<input type="checkbox" checked=""/);
    expect(on).toContain(VIEWER_OLD_COPY_SETTING.on);
    expect(renderToStaticMarkup(createElement(ViewerVersionsCard, { api: noBackend, initialSummary: null, initialSettings: null }))).toBe("");
  });

  it("a save in a folder AI tools load by themselves says why its copy isn't next to it, with the folder button", () => {
    expect(view).toContain("setOldCopyNote(result.oldCopyNote ? { key: tab.key, text: result.oldCopyNote } : null)");
    const note = slice(view, "{shownOldCopyNote ? (", ") : null}");
    expect(note).toContain("openOldCopiesFolder(tab.path)");
    expect(note).toContain("VIEWER_COPY.openOldCopiesFolder");
    expect(VIEWER_COPY.openOldCopiesFolder).toBe("Open the old copies folder");
  });
});

describe("V1: a draft is never lost to a put back", () => {
  it("asks before putting back an unfinished save, and says a waiting draft stays", () => {
    expect(VIEWER_COPY.interruptedPutBackQuestion("plan.md", "25/09/2026, 10:00")).toBe(
      "Put the text from before that save back into plan.md? The text the file has now is kept as a new old copy first. Your draft from 25/09/2026, 10:00 stays in Code Hangar: putting back doesn't delete it, and it's still there when you choose Edit text."
    );
    expect(VIEWER_COPY.interruptedPutBackQuestion("plan.md", null)).not.toContain("draft");
    const putBack = slice(view, "const putBackInterrupted", "const keepInterrupted");
    expect(putBack.indexOf("requestConfirm(VIEWER_COPY.interruptedPutBackQuestion")).toBeGreaterThan(-1);
    expect(putBack.indexOf("requestConfirm(")).toBeLessThan(putBack.indexOf("api.oldCopyRestore"));
    expect(putBack).toContain("settle: (outcome) => settlePutBack(key, name, outcome,");
  });

  it("no put back path deletes the draft; it is read again so it waits to be continued", () => {
    const settle = slice(view, "const settlePutBack", "const applyKeptOnRestored");
    for (const path of [
      slice(view, "const putBackInterrupted", "const keepInterrupted"),
      slice(view, "const undoLastSave", "const discardDraft"),
      settle,
      slice(view, "onRestored={(result) => {", "}}")
    ]) {
      expect(path).not.toContain("draftDiscard");
      expect(path).not.toContain("forgetStoredDraft");
    }
    for (const path of [slice(view, "const putBackInterrupted", "const keepInterrupted"), slice(view, "const undoLastSave", "const discardDraft")]) {
      expect(path).toContain("settlePutBack(key, name, outcome,");
    }
    expect(settle).toContain("keepDraftAfterPutBack(key)");
    expect(slice(view, "onRestored={(result) => {", "}}")).toContain("keepDraftAfterPutBack(tab.key)");
    const keep = slice(view, "const keepDraftAfterPutBack", "const openOldCopiesFolder");
    expect(keep).toContain("resetDraftRead(key)");
    expect(keep).toContain("draftAppliedRef.current.delete(key)");
  });
});

describe("V7: Put back from the list binds to the file as shown", () => {
  it("passes the shown file's hash and never reads the file again to get one", () => {
    const putBack = slice(versions, "async function putBackWith", "async function removeVersion");
    expect(putBack).not.toContain("api.open(");
    expect(putBack).toContain("return await run(expectedHash)");
    expect(putBack.indexOf("if (!expectedHash)")).toBeLessThan(putBack.indexOf("requestConfirm("));
    expect(VIEWER_PUT_BACK_NEEDS_RELOAD).toContain("Reload it, then try again. Nothing was changed.");
    expect(view).toContain("expectedHash={doc.contentHash ?? null}");
  });
});

describe("V8: a continued draft keeps the hash it was made from", () => {
  it("keeps the older hash through every later save of the draft", () => {
    expect(viewerContinuedDraftBase("h-old", "h-now")).toBe("h-old");
    expect(viewerContinuedDraftBase("h-now", "h-now")).toBeNull();
    expect(viewerDraftBase("h-old", "h-now")).toBe("h-old");
    expect(viewerDraftBase(null, "h-now")).toBe("h-now");
    expect(viewerDraftBase(undefined, "h-now")).toBe("h-now");
    // Autosave, Save draft and closing a tab all save against it.
    expect(view).toContain("persistDraft(draftKey, draftPath, draftBase(draftKey, draftBaselineHash), draftText, false)");
    expect(view).toContain("persistDraft(tab.key, tab.path, draftBase(tab.key, draft.baselineHash), draft.text, true)");
    expect(view).toContain("persistDraft(target.key, target.path, draftBase(target.key, targetDraft.baselineHash), targetDraft.text, false)");
    expect(view).toContain("viewerContinuedDraftBase(stored.baseHash, draft.baselineHash)");
  });
});

describe("Start over keeps Viewer drafts and old copies", () => {
  it("says so in both choices", () => {
    const summary = startOverSummary({ connectorBuild: false, projectCount: 1, rootCount: 1 });
    expect(summary.kept).toContain("Drafts and old copies of files you edited in Viewer. Those files aren't in your projects, so Code Hangar never erases what it keeps for them");
    expect(summary.eraseRecoveryErases.join(" ")).toContain("Their drafts and old copies stay");
  });
});
