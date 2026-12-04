import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import { INITIAL_VIEWER_STATE, viewerReducer, viewerDirtyCount, viewerUnkeptCount, type ViewerAction, type ViewerState } from "../standalone/standaloneSession";
import type { StandaloneDocument } from "../standalone/standaloneTypes";
import type { StandaloneSessionHandle } from "../standalone/useStandaloneSession";
import type { FilePreview } from "../types";
import StandaloneDocumentView, { VIEWER_COPY, VIEWER_EDIT_REASONS, viewerEditReason } from "../views/StandaloneDocumentView";
import { viewerHiddenCountLine, viewerLockedRowLabel } from "../views/StandaloneFolderList";

function preview(overrides: Partial<FilePreview & { textEncoding?: string }> = {}): FilePreview {
  return {
    nodeId: -1, projectId: -1, path: "C:\\notes\\todo.md", displayPath: "C:\\notes\\todo.md", displayName: "todo.md",
    mode: "rendered", state: "ready", fileKind: "markdown", truncated: false, previewLimitBytes: 1_048_576, wasRevealed: false,
    source: "# Todo\n", renderedHtml: "<h1>Todo</h1>", headings: ["Todo"], links: [], sizeBytes: 7,
    ...overrides
  };
}

function doc(overrides: Partial<StandaloneDocument> = {}, previewOverrides: Partial<FilePreview & { textEncoding?: string }> = {}): StandaloneDocument {
  return {
    inputPath: "C:\\notes\\todo.md", folder: "C:\\notes", preview: preview(previewOverrides), contentHash: null,
    facts: { encoding: "utf-8", sizeBytes: 7, readOnlyAttribute: false, otherNames: 0 }, editable: true, notEditableReason: null,
    interruptedSave: null, ...overrides
  };
}

function handle(actions: ViewerAction[]): StandaloneSessionHandle {
  const state: ViewerState = actions.reduce(viewerReducer, INITIAL_VIEWER_STATE);
  return {
    session: state.session,
    dirtyCount: viewerDirtyCount(state),
    unkeptCount: viewerUnkeptCount(state),
    dispatch: vi.fn(),
    openFromWindows: vi.fn(),
    openFolderFromWindows: vi.fn(),
    openFile: vi.fn(),
    markResolved: vi.fn(),
    markListUnavailable: vi.fn(),
    markCheckFailed: vi.fn(),
    handOff: vi.fn(() => null),
    isOpenInViewer: vi.fn(() => false),
    hasUnsavedChanges: vi.fn(() => false),
    expand: vi.fn(),
    exit: vi.fn(),
    stateRef: { current: state }
  };
}

// Static markup escapes quotes; the assertions read the text as a person would.
function decode(html: string): string {
  return html.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}

function render(viewer: StandaloneSessionHandle, mutationAvailable = true, initialStoredDrafts?: Record<string, null>) {
  return decode(renderToStaticMarkup(createElement(StandaloneDocumentView, {
    viewer,
    mutationAvailable,
    requestConfirm: vi.fn(async () => true),
    setStatusText: vi.fn(),
    onExit: vi.fn(),
    onOpenAnotherFile: vi.fn(),
    onAddFolderToProjects: vi.fn(),
    initialStoredDrafts
  })));
}

const KEY = "c:/notes/todo.md";
const loaded = (value: StandaloneDocument): ViewerAction[] => [
  { type: "docLoading", key: KEY, seq: 1 },
  { type: "docLoaded", key: KEY, seq: 1, doc: value }
];

function buttonWith(html: string, text: string): string {
  const match = html.match(new RegExp(`<button[^>]*>(?:(?!</button>).)*${text}(?:(?!</button>).)*</button>`));
  expect(match, `button "${text}"`).not.toBeNull();
  return match![0];
}

describe("Viewer banner", () => {
  it("while checking: says so, and offers neither Add nor Edit (G7)", () => {
    const html = render(handle([{ type: "openFile", path: "C:\\notes\\todo.md", resolved: false, firstFrame: preview(), seq: 1 }]));
    expect(html).toContain("Viewer: todo.md");
    expect(html).toContain("Checking whether todo.md is in your projects…");
    expect(buttonWith(html, "Add its folder to my projects")).toContain("disabled");
    const edit = buttonWith(html, "Edit text");
    expect(edit).toContain("disabled");
    expect(edit).toContain(VIEWER_EDIT_REASONS.checking);
    expect(html).toContain("<h1>Todo</h1>");
  });

  it("outside your projects: says nothing is added, and offers Add, Open another file and Exit", () => {
    // Once the draft Code Hangar keeps for this file has been read (CH-P1-09).
    const html = render(handle([{ type: "openFile", path: "C:\\notes\\todo.md", resolved: true, seq: 1 }, ...loaded(doc())]), true, { [KEY]: null });
    expect(html).toContain(VIEWER_COPY.file("C:\\notes\\todo.md"));
    expect(buttonWith(html, "Add its folder to my projects")).not.toContain("disabled");
    expect(buttonWith(html, "Open another file…")).toContain(VIEWER_COPY.openAnotherHelp);
    expect(buttonWith(html, "Exit Viewer")).toContain(VIEWER_COPY.exitHelp);
    expect(buttonWith(html, "Edit text")).not.toContain("disabled");
    expect(html).not.toMatch(/standalone|ad-hoc|catalog/i);
  });

  it("when the project list couldn't open: reading works, editing stays off", () => {
    const html = render(handle([{ type: "openFile", path: "C:\\notes\\todo.md", resolved: false, seq: 1 }, { type: "listUnavailable" }, ...loaded(doc())]));
    expect(html).toContain(VIEWER_COPY.listUnavailable);
    expect(buttonWith(html, "Edit text")).toContain("disabled");
    expect(buttonWith(html, "Add its folder to my projects")).toContain("disabled");
  });

  it("a folder: lists it, and asks to choose a file when none is open", () => {
    const html = render(handle([
      { type: "openFolder", root: "D:\\docs", seq: 1 },
      { type: "listingLoaded", placeKey: "d:/docs", relativePath: "", listing: {
        root: "D:\\docs", hiddenCount: 3, truncated: true, entries: [
          { name: "guides", relativePath: "guides", path: "D:\\docs\\guides", kind: "folder", openable: false, expandable: true },
          { name: "notes.md", relativePath: "notes.md", path: "D:\\docs\\notes.md", kind: "file", openable: true, expandable: false, sizeBytes: 2048 },
          { name: ".env", relativePath: ".env", path: "D:\\docs\\.env", kind: "file", openable: false, expandable: false, reason: "Hidden to protect private data" },
          { name: "shortcut.md", relativePath: "shortcut.md", path: "D:\\docs\\shortcut.md", kind: "link", openable: false, expandable: false }
        ]
      } }
    ]));
    expect(html).toContain(VIEWER_COPY.folder("D:\\docs"));
    expect(html).toContain("Files in D:\\docs");
    expect(html).toContain(VIEWER_COPY.nothingChosen);
    expect(html).toContain("notes.md");
    expect(html).toContain("Hidden to protect private data");
    expect(html).toContain("Link: Code Hangar doesn't follow links");
    expect(html).toContain("Showing the first 2,000 items in this folder.");
    expect(html).toContain("3 other files aren't shown because they aren't Markdown or text.");
  });

  it("plain subfolders aren't labelled private; only the backend's reason labels a folder (N9)", () => {
    const html = render(handle([
      { type: "openFile", path: "C:\\CH-accept\\loose-note.md", resolved: true, seq: 1 },
      { type: "listingLoaded", placeKey: "c:/CH-accept", relativePath: "", listing: {
        root: "C:\\CH-accept", hiddenCount: 0, truncated: false, entries: [
          { name: "m1", relativePath: "m1", path: "C:\\CH-accept\\m1", kind: "folder", openable: false, expandable: false, reason: "In your projects: open it there" },
          { name: "md", relativePath: "md", path: "C:\\CH-accept\\md", kind: "folder", openable: false, expandable: true },
          { name: "outside", relativePath: "outside", path: "C:\\CH-accept\\outside", kind: "folder", openable: false, expandable: true },
          { name: "loose-note.md", relativePath: "loose-note.md", path: "C:\\CH-accept\\loose-note.md", kind: "file", openable: true, expandable: false }
        ]
      } }
    ]));
    expect(html).toContain("outside");
    expect(html).toContain("In your projects: open it there");
    expect(html).not.toContain("Hidden to protect private data");
  });
});

describe("Viewer document", () => {
  it("never offers Show contents or Protected files settings for a private file outside your projects (#8, #19)", () => {
    const html = render(handle([
      { type: "openFile", path: "C:\\notes\\api-token.txt", resolved: true, seq: 1 },
      { type: "docLoading", key: "c:/notes/api-token.txt", seq: 1 },
      { type: "docLoaded", key: "c:/notes/api-token.txt", seq: 1, doc: doc({ editable: false }, { path: "C:\\notes\\api-token.txt", displayName: "api-token.txt", state: "blocked", source: null, renderedHtml: null, blockedReason: "This file is hidden because it may contain private data. Allow it in Settings." }) }
    ]));
    expect(html).not.toContain("Show contents");
    expect(html).not.toContain("Open Protected files");
    expect(html).toContain("Code Hangar shows private files only inside your projects.");
    expect(buttonWith(html, "Edit text")).toContain(VIEWER_EDIT_REASONS.private);
  });

  it("says comments need the folder in your projects, and writes none", () => {
    const html = render(handle([{ type: "openFile", path: "C:\\notes\\todo.md", resolved: true, seq: 1 }, ...loaded(doc())]));
    expect(html).toContain(VIEWER_COPY.comments);
    expect(html).not.toContain("Add comment");
  });

  it("shows an interrupted save with both choices, where the text from before is, and the hard-link note", () => {
    const html = render(handle([{ type: "openFile", path: "C:\\notes\\todo.md", resolved: true, seq: 1 }, ...loaded(doc({
      interruptedSave: { startedAt: "2026-09-25T10:00:00Z", currentHash: "abc", oldCopyPath: "C:\\notes\\todo.old.md", oldCopyDepth: 1, beforeHash: "before" },
      facts: { encoding: "utf-8", sizeBytes: 7, readOnlyAttribute: false, otherNames: 2 }
    }))]));
    expect(html).toContain(VIEWER_COPY.interruptedTitle);
    expect(html).toContain(VIEWER_COPY.interruptedBody("todo.old.md"));
    expect(html).toContain("kept in Code Hangar's old copies folder as todo.old.md");
    expect(html).toContain("Put back the text from before");
    expect(html).toContain("Keep the file as it is");
    expect(html).toContain("This file also appears under 2 other names (a hard link). Saving changes it under every name.");
  });

  it("says why a read-only edition can't edit", () => {
    const html = render(handle([{ type: "openFile", path: "C:\\notes\\todo.md", resolved: true, seq: 1 }, ...loaded(doc())]), false);
    expect(buttonWith(html, "Edit text")).toContain(VIEWER_EDIT_REASONS.edition);
    expect(html).not.toContain("Previous versions");
  });
});

describe("why Edit text is off in Viewer (#27)", () => {
  const base = { mutationAvailable: true, resolved: true, listUnavailable: false };
  it("gives each reason before any typing", () => {
    expect(viewerEditReason({ ...base, doc: doc() })).toBeNull();
    expect(viewerEditReason({ ...base, mutationAvailable: false, doc: doc() })).toBe(VIEWER_EDIT_REASONS.edition);
    expect(viewerEditReason({ ...base, resolved: false, doc: doc() })).toBe(VIEWER_EDIT_REASONS.checking);
    expect(viewerEditReason({ ...base, listUnavailable: true, doc: doc() })).toBe(VIEWER_EDIT_REASONS.listUnavailable);
    expect(viewerEditReason({ ...base, doc: null })).toBe(VIEWER_EDIT_REASONS.reading);
    expect(viewerEditReason({ ...base, doc: doc({ facts: { readOnlyAttribute: true } }) })).toBe(VIEWER_EDIT_REASONS.readOnly);
    // UTF-16 and this PC's own code page are edited and saved back the same way.
    expect(viewerEditReason({ ...base, doc: doc({ facts: { encoding: "utf-16le" } }) })).toBeNull();
    expect(viewerEditReason({ ...base, doc: doc({ facts: null }, { textEncoding: "windows-1252" }) })).toBeNull();
    expect(viewerEditReason({ ...base, doc: doc({ facts: { encoding: "windows-1251" } }) })).toBeNull();
    expect(viewerEditReason({ ...base, doc: doc({ facts: { encoding: "not-utf-8" } }) })).toBe("Code Hangar can't read this file's text exactly (it isn't UTF-8, UTF-16 or this PC's own code page), so it can show it but not edit it.");
    expect(viewerEditReason({ ...base, doc: doc({}, { truncated: true }) })).toBe(VIEWER_EDIT_REASONS.tooLong);
    expect(viewerEditReason({ ...base, doc: doc({ facts: { sizeBytes: 3 * 1024 * 1024 } }) })).toBe(VIEWER_EDIT_REASONS.tooLong);
    expect(viewerEditReason({ ...base, doc: doc({}, { state: "blocked", blockedReason: "This is a link or junction." }) })).toBe(VIEWER_EDIT_REASONS.linkOrOnline);
    expect(viewerEditReason({ ...base, doc: doc({ editable: false, notEditableReason: "Code Hangar doesn't change private or protected files." }) })).toBe(VIEWER_EDIT_REASONS.private);
  });
});

describe("Viewer folder rows", () => {
  it("labels rows that can't be opened and counts hidden files", () => {
    expect(viewerLockedRowLabel({ kind: "file", openable: true })).toBeNull();
    expect(viewerLockedRowLabel({ kind: "file", openable: false, reason: "Never shown" })).toBe("Never shown");
    expect(viewerLockedRowLabel({ kind: "link", openable: false })).toBe("Link: Code Hangar doesn't follow links");
    expect(viewerLockedRowLabel({ kind: "file", openable: false })).toBe("Hidden to protect private data");
    // N9: a plain folder is never "openable" (only files open), and isn't private either.
    expect(viewerLockedRowLabel({ kind: "folder", openable: false, expandable: true })).toBeNull();
    expect(viewerLockedRowLabel({ kind: "folder", openable: false, expandable: false, reason: "In your projects: open it there" })).toBe("In your projects: open it there");
    expect(viewerHiddenCountLine(0)).toBeNull();
    expect(viewerHiddenCountLine(1)).toBe("1 other file isn't shown because it isn't Markdown or text.");
  });
});
