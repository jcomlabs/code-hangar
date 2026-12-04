import { describe, expect, it } from "vitest";

import { shellPreviewMode } from "../shellOpen";
import {
  batchOwnership,
  coldStartRoute,
  folderChoiceRoute,
  inspectedRoute,
  openedProjectStatus,
  projectEditPendingReason,
  viewerExitQuestion,
  viewerFileName,
  viewerParentFolder,
  viewerPathFoldKey,
  viewerPathKey,
  viewerStartingFile
} from "../standalone/standaloneRouting";
import { encodingEditReason, encodingReadingNotice, textEncodingEditable } from "../standalone/textEncoding";
import { viewerLinkRequest } from "../standalone/viewerDocumentRules";

describe("where a path opened from outside goes", () => {
  it("routes by what the project list says", () => {
    const table = [
      [{ knownProjectRoot: "C:\\work\\app", targetKind: "file" as const }, "project"],
      [{ knownProjectRoot: "C:\\work\\app", targetKind: "folder" as const }, "project"],
      [{ knownProjectRoot: null, targetKind: "file" as const }, "viewer"],
      [{ knownProjectRoot: null, targetKind: "folder" as const }, "ask"]
    ] as const;
    for (const [inspection, route] of table) expect(inspectedRoute(inspection)).toBe(route);
  });

  it("paints a cold-start file in Viewer unchecked, and maps the folder choices", () => {
    expect(coldStartRoute(true)).toBe("viewer-unresolved");
    expect(coldStartRoute(false)).toBe("wait");
    expect(folderChoiceRoute("viewer")).toBe("viewer-folder");
    expect(folderChoiceRoute("automatic")).toBe("add-and-scan");
    expect(folderChoiceRoute("manual")).toBe("add-and-scan");
    expect(folderChoiceRoute("cancel")).toBe("cancel");
  });

  it("opens every path of a batch, and gives focus only to the latest (G1)", () => {
    expect(batchOwnership(3, 3, 1, 1, false)).toBe("foreground");
    expect(batchOwnership(1, 3, 1, 1, false)).toBe("background");
    expect(batchOwnership(1, 3, 1, 2, false)).toBe("superseded");
    // The person's own navigation always wins over a pending open.
    expect(batchOwnership(3, 3, 1, 1, true)).toBe("superseded");
  });

  it("keeps a paused project paused and says so", () => {
    expect(openedProjectStatus("notes.md", "Docs", false)).toBeNull();
    expect(openedProjectStatus("notes.md", "Docs", true)).toBe("notes.md is open. Docs is paused, so Code Hangar didn't scan it. Resume it in Settings › Project folders to update its list.");
  });

  it("explains a disabled Edit text for a project file not yet in the list (#28)", () => {
    expect(projectEditPendingReason(false)).toBe("Edit text turns on once Code Hangar adds this file to its list. That happens when the project finishes scanning.");
    expect(projectEditPendingReason(true)).toContain("This project is paused");
  });

  it("asks before closing Viewer with unsaved changes", () => {
    expect(viewerExitQuestion(1)).toBe("Close Viewer and discard your unsaved changes to 1 file? The files on disk stay as they are.");
    expect(viewerExitQuestion(3)).toBe("Close Viewer and discard your unsaved changes to 3 files? The files on disk stay as they are.");
  });
});

describe("paths in Viewer", () => {
  it("compares paths like Windows and names files and folders", () => {
    // Separators, the \\?\ prefix, a trailing separator and the drive letter's case never name another file...
    expect(viewerPathKey("\\\\?\\C:\\Notes\\TODO.md")).toBe(viewerPathKey("c:/Notes/TODO.md"));
    expect(viewerPathKey("\\\\?\\UNC\\server\\share\\a.md")).toBe(viewerPathKey("\\\\server\\share\\a.md"));
    expect(viewerPathKey("D:\\docs\\")).toBe("d:/docs");
    // ...but letter case can: a folder that tells case apart holds Notas.md and notas.md as two files.
    expect(viewerPathKey("C:\\Notes\\TODO.md")).not.toBe(viewerPathKey("C:\\notes\\todo.md"));
    expect(viewerPathFoldKey("C:\\Notes\\TODO.md")).toBe(viewerPathFoldKey("c:/notes/todo.md"));
    expect(viewerFileName("C:\\notes\\todo.md")).toBe("todo.md");
    expect(viewerFileName("D:\\docs\\")).toBe("docs");
    expect(viewerParentFolder("C:\\notes\\todo.md")).toBe("C:\\notes");
    expect(viewerParentFolder("C:\\todo.md")).toBe("C:\\");
  });

  it("splits a link into a path and a section, and treats a pure #section as a scroll", () => {
    expect(viewerLinkRequest("#setup")).toEqual({ kind: "fragment", fragment: "setup" });
    expect(viewerLinkRequest("guide.md#install%20steps")).toEqual({ kind: "path", path: "guide.md", fragment: "install steps" });
    expect(viewerLinkRequest("docs/other.md")).toEqual({ kind: "path", path: "docs/other.md", fragment: null });
    expect(viewerLinkRequest("")).toEqual({ kind: "ignore" });
    expect(viewerLinkRequest(null)).toEqual({ kind: "ignore" });
  });

  it("opens a folder on its most important context file only", () => {
    const entries = [
      { name: "notes.md", kind: "file", openable: true, contextPriority: -40 },
      { name: "CLAUDE.md", kind: "file", openable: true, contextPriority: -90 },
      { name: "README.md", kind: "file", openable: true, contextPriority: -100 },
      { name: "docs", kind: "folder", openable: false, contextPriority: null }
    ];
    expect(viewerStartingFile(entries)?.name).toBe("README.md");
    expect(viewerStartingFile(entries.filter((entry) => entry.name !== "README.md" && entry.name !== "CLAUDE.md"))).toBeNull();
    expect(viewerStartingFile([{ name: "README.md", kind: "file", openable: false, contextPriority: -100 }])).toBeNull();
  });

  it("renders .mdc like the other Markdown extensions (#12)", () => {
    for (const name of ["a.md", "b.markdown", "c.mdx", "d.mdc", "E.MDC"]) expect(shellPreviewMode(`C:\\x\\${name}`)).toBe("rendered");
    expect(shellPreviewMode("C:\\x\\notes.txt")).toBe("source");
  });
});

describe("only UTF-8 text can be edited (#27)", () => {
  it("offers editing only for UTF-8, with or without a byte order mark", () => {
    expect(textEncodingEditable({ state: "ready", textEncoding: "utf-8" })).toBe(true);
    expect(textEncodingEditable({ state: "ready", textEncoding: "utf-8-bom" })).toBe(true);
    // An older backend sends no encoding; the save path still refuses non-UTF-8.
    expect(textEncodingEditable({ state: "ready" })).toBe(true);
    for (const encoding of ["utf-16le", "utf-16be", "windows-1252", "not-utf-8"]) {
      expect(textEncodingEditable({ state: "ready", textEncoding: encoding })).toBe(false);
    }
    expect(textEncodingEditable({ state: "blocked", textEncoding: "utf-8" })).toBe(false);
    expect(textEncodingEditable(null)).toBe(false);
  });

  it("says why before any typing, and notes the encoding when reading", () => {
    expect(encodingEditReason("utf-8")).toBeNull();
    expect(encodingEditReason("utf-16le")).toBe("This file is saved as UTF-16 text. Code Hangar can show it but can edit only UTF-8 text.");
    expect(encodingEditReason("windows-1252")).toBe("This file isn't saved as UTF-8, so Code Hangar can show it but not edit it.");
    expect(encodingEditReason("not-utf-8")).toBe("This file isn't saved as UTF-8, so Code Hangar can show it but not edit it.");
    expect(encodingReadingNotice("utf-8")).toBeNull();
    expect(encodingReadingNotice("utf-16be")).toContain("It's shown as written");
    expect(encodingReadingNotice("windows-1252")).toContain("Western European (Windows-1252)");
    expect(encodingReadingNotice("not-utf-8")).toContain("some characters show as \uFFFD");
  });
});
