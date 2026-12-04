import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { explorerPathKey } from "../explorerPaths";
import { breadcrumbs, driveStatusLine, effectiveMark, entrySizeLabel, MARK_LABELS, measuredAgo } from "../views/ExplorerView";
import type { ExplorerDrive } from "../types";

const drive = (extra: Partial<ExplorerDrive> = {}): ExplorerDrive => ({
  letter: "C:", path: "C:\\", label: "", fileSystem: "NTFS", connection: "internal",
  totalBytes: 100, freeBytes: 40, measuredAt: null, measuredBytes: null, measuredFiles: null,
  measureComplete: false, measuring: null, ...extra
});

/**
 * Explorer (owner decisions, 20 Nov 2026): every folder on the PC's drives with its
 * size; four colors; a project's root opens the project; measuring runs on its own
 * after Find all and Refresh, only on internal drives.
 */
describe("Explorer", () => {
  it("has the four colors the owner chose", () => {
    expect(Object.keys(MARK_LABELS).sort()).toEqual(["containsProject", "looksLikeProject", "none", "project"]);
  });

  it("colors a folder Find all suggested but that isn't added, and never a file", () => {
    const suggested = new Set([explorerPathKey("C:\\Work\\Side-Project\\")]);
    expect(effectiveMark({ mark: "none", path: "c:/work/side-project", kind: "folder" }, suggested)).toBe("looksLikeProject");
    expect(effectiveMark({ mark: "project", path: "C:\\Work\\Side-Project", kind: "folder" }, suggested)).toBe("project");
    expect(effectiveMark({ mark: "none", path: "C:\\Work\\Side-Project", kind: "file" }, suggested)).toBe("none");
  });

  it("compares paths without case, slashes, prefixes or trailing separators", () => {
    expect(explorerPathKey("\\\\?\\C:\\Users\\Me\\")).toBe("c:\\users\\me");
    expect(explorerPathKey("C:/Users/Me")).toBe("c:\\users\\me");
  });

  it("shows a size, an unmeasured folder, and a link that isn't followed", () => {
    expect(entrySizeLabel({ bytes: 1536, kind: "folder" })).toBe("1.5 KB");
    expect(entrySizeLabel({ bytes: null, kind: "folder" })).toBe("…");
    expect(entrySizeLabel({ bytes: 0, kind: "link" })).toBe("link");
  });

  it("builds a clickable path from the drive down", () => {
    expect(breadcrumbs("C:\\")).toEqual([["C:", "C:\\"]]);
    expect(breadcrumbs("C:\\Users\\me")).toEqual([["C:", "C:\\"], ["Users", "C:\\Users"], ["me", "C:\\Users\\me"]]);
  });

  it("says when a drive was measured, and that external drives wait for the button", () => {
    const now = Date.parse("2026-11-20T12:00:00Z");
    expect(measuredAgo("2026-11-20T11:57:00Z", now)).toBe("3 min ago");
    expect(measuredAgo(null, now)).toBe("never");
    // Nothing is measured unasked (owner, 24 Nov 2026): browsing comes first, on any drive.
    expect(driveStatusLine(drive(), null)).toBe("Not measured yet. You can browse it now; press Measure this drive to see sizes.");
    expect(driveStatusLine(drive({ connection: "external" }), null)).toBe(driveStatusLine(drive(), null));
    expect(driveStatusLine(drive(), { drive: "C:", path: "C:\\", state: "running", files: 1_500_000, folders: 1, bytes: 1024, elapsedMs: 1, message: null }))
      .toBe("Measuring… 1.5 M files, 1.0 KB so far");
  });

  it("offers to measure the folders not measured yet right there, whether or not the drive was measured", () => {
    // BV-8: a drive measurement keeps only its biggest folders, so the note's own
    // button measures the folder shown (and keeps each folder in it).
    const view = readFileSync(new URL("../views/ExplorerView.tsx", import.meta.url), "utf8") as string;
    const note = view.slice(view.indexOf("not measured yet."), view.indexOf("not measured yet.") + 1200);
    expect(note).toContain("onClick={() => void rescanFolder(listing.path)}");
    expect(note).toContain(">Measure sizes here</button>");
    expect(note).not.toContain(">Rescan sizes</button>");
  });

  it("distinguishes the sidebar project list from Projects navigation, loads Explorer on demand, and never measures a drive unasked", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toContain('aria-label="Show projects or every folder"');
    expect(app).toMatch(/onClick=\{\(\) => setSidebarMode\("projects"\)\}[\s\S]*?>\s*Project list\s*<\/button>/);
    expect(app).toContain('const ExplorerView = lazy(() => import("./views/ExplorerView")');
    expect(app).not.toMatch(/^import .*from "\.\/views\/ExplorerView"/m);
    expect(app).not.toContain("explorerMeasureAuto");
    // A project's root opens the project, the same as a click in Projects.
    expect(app).toMatch(/onOpenProject=\{\(projectId\) => \{\s*setSidebarMode\("projects"\);\s*selectProject\(projectId\);/);
    // Review & clean on any folder goes through the same safe review (a temporary look).
    expect(app).toContain("onReviewFolder={(path) => void runInvestigate(path)}");
  });

  it("offers the right-click items the owner approved", () => {
    const view = readFileSync(new URL("../views/ExplorerView.tsx", import.meta.url), "utf8") as string;
    for (const label of ["Show in File Explorer", "Copy path", "Open project", "Add as project", "Search this folder for projects", "Review & clean", "Rescan sizes", "Measure this drive"]) {
      expect(view).toContain(`label: "${label}"`);
    }
  });
});
