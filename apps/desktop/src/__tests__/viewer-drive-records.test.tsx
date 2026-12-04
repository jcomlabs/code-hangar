// F9 (round 3): Viewer records are kept per
// drive, not per drive letter. Records an earlier Code Hangar kept by drive
// letter stay listed and usable, and a draft that may be another drive's is
// never brought back on its own or written over.
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import type { StandaloneApi } from "../standalone/standaloneApi";
import { viewerDraftHeldBack, viewerDraftStep } from "../standalone/viewerDocumentRules";
import { VIEWER_COPY } from "../views/StandaloneDocumentView";
import { StandalonePreviousVersions, viewerOldCopiesWhere } from "../views/StandalonePreviousVersions";

const view = readFileSync(new URL("../views/StandaloneDocumentView.tsx", import.meta.url), "utf8") as string;
const editApi = readFileSync(new URL("../standalone/standaloneEditApi.ts", import.meta.url), "utf8") as string;

function decode(html: string): string {
  return html.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}

function slice(source: string, from: string, to: string): string {
  const start = source.indexOf(from);
  expect(start).toBeGreaterThan(-1);
  const end = source.indexOf(to, start);
  expect(end).toBeGreaterThan(start);
  return source.slice(start, end);
}

const noBackend = new Proxy({}, { get: () => () => { throw new Error("no backend call expected"); } }) as unknown as StandaloneApi;

describe("a draft kept under the drive letter", () => {
  it("is held back only when it is from the earlier layout and the file isn't its text", () => {
    expect(viewerDraftHeldBack({ olderLayout: true, fileMatches: false })).toBe(true);
    expect(viewerDraftHeldBack({ olderLayout: true })).toBe(true);
    expect(viewerDraftHeldBack({ olderLayout: true, fileMatches: true })).toBe(false);
    expect(viewerDraftHeldBack({ olderLayout: false, fileMatches: false })).toBe(false);
    expect(viewerDraftHeldBack({})).toBe(false);
    expect(viewerDraftHeldBack(null)).toBe(false);
  });

  it("is never brought back on its own, and doesn't stop this file's own draft", () => {
    const apply = slice(view, "// Edit text continues a waiting draft where it was left.", "// Scroll to the section");
    expect(apply.indexOf("if (viewerDraftHeldBack(stored)) return;")).toBeGreaterThan(-1);
    expect(apply.indexOf("if (viewerDraftHeldBack(stored)) return;")).toBeLessThan(apply.indexOf("draftAppliedRef.current.add(tab.key)"));
    // Typing keeps its own draft (under the drive), never over the older one.
    expect(view).toContain("waiting: storedWaiting && !storedHeldBack");
    expect(viewerDraftStep({ read: true, waiting: false, dirty: true, onDisk: false })).toBe("save");
    // A held-back draft isn't this file's own draft on disk, so nothing forgets it.
    const read = slice(view, "api.draftRead(path)", "const bumpDraftGeneration");
    expect(read).toContain("if (stored && !viewerDraftHeldBack(stored)) draftOnDiskRef.current.add(key)");
  });

  it("says plainly it may be another drive's, and the person chooses", () => {
    const text = VIEWER_COPY.draftOtherDrive("plan.md", "25/09/2026, 10:00");
    expect(text).toContain("kept before it told drives apart");
    expect(text).toContain("may belong to another drive that used the same letter");
    expect(text).toContain("isn't mixed into this file");
    expect(view).toContain("Continue this draft anyway");
    expect(VIEWER_COPY.draftOtherDriveDeleteQuestion("plan.md")).toContain("can't be brought back");
    const remove = slice(view, "const deleteOlderDraft", "const editor");
    expect(remove.indexOf("requestConfirm(")).toBeLessThan(remove.indexOf("api.draftDeleteOlder("));
    // Continue never goes over text typed since.
    const resume = slice(view, "const continueOlderDraft", "const deleteOlderDraft");
    expect(resume.indexOf("viewerDraftDirty(draft)")).toBeLessThan(resume.indexOf("api.draftContinueOlder("));
    expect(editApi).toContain('"standalone_draft_continue_older", { path }');
    expect(editApi).toContain('"standalone_draft_delete_older", { path }');
  });
});

describe("records kept by an earlier Code Hangar by drive letter", () => {
  it("an unfinished save recorded that way says it may be another drive's", () => {
    expect(VIEWER_COPY.interruptedOlderLayout).toContain("before it told drives apart");
    expect(VIEWER_COPY.interruptedPutBackQuestion("plan.md", null, true)).toContain("may be about that drive's file");
    expect(VIEWER_COPY.interruptedPutBackQuestion("plan.md", null)).not.toContain("drives apart");
  });

  it("old copies kept that way are listed apart, with Compare and Put back", () => {
    const html = decode(renderToStaticMarkup(createElement(StandalonePreviousVersions, {
      path: "E:\\notes\\plan.md", name: "plan.md", revision: 0, expectedHash: "shown",
      canPutBack: true, requestConfirm: vi.fn(async () => true), onRestored: vi.fn(), setStatusText: vi.fn(), api: noBackend,
      initialVersions: [],
      initialOldCopies: [
        { depth: 1, name: "plan.old.md", path: "C:\\data\\old-copies\\vol-AAAA1111\\notes\\plan.old.md", location: "appFolder", folder: "C:\\data\\old-copies\\vol-AAAA1111\\notes", bytes: 20, blake3: "h1" },
        { depth: 1, name: "plan.old.md", path: "C:\\data\\old-copies\\E\\notes\\plan.old.md", location: "appFolderEarlier", folder: "C:\\data\\old-copies\\E\\notes", bytes: 10, blake3: "h2" }
      ]
    })));
    expect(html).toContain(viewerOldCopiesWhere("plan.md", "E:\\notes", "appFolder"));
    expect(html).toContain(viewerOldCopiesWhere("plan.md", "E:\\notes", "appFolderEarlier"));
    expect(html).toContain("compare before putting one back");
    expect(html).not.toContain(viewerOldCopiesWhere("plan.md", "E:\\notes", "nextToFile"));
    expect(html.match(/> Put back<\/button>/g)).toHaveLength(2);
    expect(html.match(/> Compare<\/button>/g)).toHaveLength(2);
  });
});
