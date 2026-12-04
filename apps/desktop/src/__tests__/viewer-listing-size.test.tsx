import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import {
  INITIAL_VIEWER_STATE,
  listingKey,
  viewerActivePlace,
  viewerReducer,
  withListedFileSize,
  type ViewerAction,
  type ViewerState
} from "../standalone/standaloneSession";
import type { StandaloneDocument, StandaloneFolderEntry, StandaloneFolderListing } from "../standalone/standaloneTypes";
import type { FilePreview } from "../types";
import { StandaloneFolderList } from "../views/StandaloneFolderList";

// QA build g: the Viewer's folder list kept a file's size from when its level was listed, so
// after a real save it still said 37 B for a file that had become 64 B. Every document load
// (and a save or a put back reloads the document) now brings that row's size up to date.

const KEY = "d:/docs/notes.md";
const PLACE = "d:/docs";

function run(actions: ViewerAction[], start: ViewerState = INITIAL_VIEWER_STATE): ViewerState {
  return actions.reduce(viewerReducer, start);
}

function entry(name: string, sizeBytes: number | null, extra: Partial<StandaloneFolderEntry> = {}): StandaloneFolderEntry {
  return { name, relativePath: name, path: `D:\\docs\\${name}`, kind: "file", openable: true, expandable: false, sizeBytes, ...extra };
}

function listing(entries: StandaloneFolderEntry[]): StandaloneFolderListing {
  return { root: "D:\\docs", entries, hiddenCount: 0, truncated: false };
}

function doc(sizeBytes: number): StandaloneDocument {
  const preview: FilePreview = {
    nodeId: -1, projectId: -1, path: "D:\\docs\\notes.md", displayPath: "D:\\docs\\notes.md", displayName: "notes.md", mode: "source",
    state: "ready", fileKind: "markdown", truncated: false, previewLimitBytes: 1024, wasRevealed: false,
    source: "# Notes\n", renderedHtml: null, headings: [], links: []
  };
  return { inputPath: preview.path, folder: "D:\\docs", preview, contentHash: "h", editable: true, facts: { sizeBytes } };
}

function listedSize(state: ViewerState, name: string): number | null | undefined {
  return state.session!.listings[listingKey(PLACE, "")].listing!.entries.find((row) => row.name === name)?.sizeBytes;
}

function opened(): ViewerState {
  return run([
    { type: "openFile", path: "D:\\docs\\notes.md", resolved: true, seq: 1 },
    { type: "listingLoaded", placeKey: PLACE, relativePath: "", listing: listing([
      entry("notes.md", 37),
      entry("other.md", 12),
      entry("secret.md", null, { openable: false, reason: "Hidden to protect private data" })
    ]) },
    { type: "docLoading", key: KEY, seq: 1 },
    { type: "docLoaded", key: KEY, seq: 1, doc: doc(37) }
  ]);
}

describe("the Viewer's folder list follows a saved file's size", () => {
  it("updates the row after a save reloads the document, and the list shows the new size", () => {
    let state = opened();
    expect(listedSize(state, "notes.md")).toBe(37);
    state = run([
      { type: "draftStart", key: KEY, baseline: "# Notes\n", baselineHash: "h" },
      { type: "draftChange", key: KEY, text: "# Notes\n\nA longer line that makes the file 64 bytes long.\n" },
      { type: "saved", key: KEY, content: "# Notes\n\nA longer line that makes the file 64 bytes long.\n", afterHash: "h2", oldCopyHash: "h", oldCopyName: "notes.old.md" },
      { type: "docLoading", key: KEY, seq: 2 },
      { type: "docLoaded", key: KEY, seq: 2, doc: doc(64) }
    ], state);
    expect(listedSize(state, "notes.md")).toBe(64);
    // Other rows, and a hidden row that never had a size, are left alone.
    expect(listedSize(state, "other.md")).toBe(12);
    expect(listedSize(state, "secret.md")).toBeNull();

    const html = renderToStaticMarkup(createElement(StandaloneFolderList, {
      place: viewerActivePlace(state.session)!,
      listings: state.session!.listings,
      expanded: state.session!.expanded,
      activeKey: KEY,
      onOpen: () => undefined,
      onExpand: () => undefined
    }));
    expect(html).toContain("64 B");
    expect(html).not.toContain("37 B");
  });

  it("updates the row after a put back reloads the document", () => {
    let state = run([{ type: "restored", key: KEY }, { type: "docLoading", key: KEY, seq: 3 }], opened());
    state = viewerReducer(state, { type: "docLoaded", key: KEY, seq: 3, doc: doc(20) });
    expect(listedSize(state, "notes.md")).toBe(20);
  });

  it("ignores a load that was overtaken, and a document without a known size", () => {
    let state = run([{ type: "docLoading", key: KEY, seq: 5 }], opened());
    // An older load answering late changes neither the document nor the row.
    state = viewerReducer(state, { type: "docLoaded", key: KEY, seq: 4, doc: doc(99) });
    expect(listedSize(state, "notes.md")).toBe(37);
    const unknown = doc(1);
    unknown.facts = null;
    unknown.preview = { ...unknown.preview, sizeBytes: null };
    state = viewerReducer(state, { type: "docLoaded", key: KEY, seq: 5, doc: unknown });
    expect(listedSize(state, "notes.md")).toBe(37);
  });

  it("finds the row in any listed level and returns the same object when nothing changes", () => {
    const listings = {
      [listingKey(PLACE, "")]: { status: "ready" as const, listing: listing([entry("notes.md", 37)]), error: null },
      [listingKey(PLACE, "sub")]: { status: "ready" as const, listing: listing([{ ...entry("deep.md", 5), relativePath: "sub\\deep.md", path: "D:\\docs\\sub\\deep.md" }]), error: null },
      [listingKey(PLACE, "broken")]: { status: "error" as const, listing: null, error: "No access" }
    };
    const next = withListedFileSize(listings, "d:/docs/sub/deep.md", 8);
    expect(next[listingKey(PLACE, "sub")].listing!.entries[0].sizeBytes).toBe(8);
    expect(next[listingKey(PLACE, "")]).toBe(listings[listingKey(PLACE, "")]);
    expect(withListedFileSize(next, "d:/docs/sub/deep.md", 8)).toBe(next);
    expect(withListedFileSize(listings, "d:/docs/missing.md", 8)).toBe(listings);
  });
});
