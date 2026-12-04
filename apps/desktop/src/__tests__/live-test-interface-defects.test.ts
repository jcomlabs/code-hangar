// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { limitedPlacesNote } from "../discoveryPlacesNote";
import { projectsInScan, scanTargetName } from "../statusBarScan";
import { recentChangesFailure, RECENT_CHANGES_STARTUP_RETRY_MS } from "../views/OverviewView";
import type { ProjectDiscoveryReport } from "../types";

// Defects found by running the release app (AI Connector edition) on 13 Oct 2026.

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
const styles = read("../styles.css");
const app = read("../App.tsx");
const appDialogs = read("../views/AppDialogs.tsx");
const overview = read("../views/OverviewView.tsx");

/** The declarations of one exact selector list, or null. */
function rule(selector: string): string | null {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp(`(?:^|\\n)${escaped} \\{([^}]*)\\}`).exec(styles);
  return match ? match[1] : null;
}

describe("Second opinion buttons inside Move to recovery folder…", () => {
  it("undo the confirm dialog's icon-row button layout for content added under the message", () => {
    // `.command-dialog.small button` lays buttons out in a 20px first column with no
    // border; "Use General AI" then wrapped one word per line.
    const base = rule(".command-dialog.small .confirm-action-extra button");
    expect(base).not.toBeNull();
    expect(base).toContain("display: inline-flex;");
    expect(base).toContain("grid-template-columns: none;");
    expect(base).toContain("width: auto;");
    expect(base).toContain("border: 1px solid var(--line);");
    expect(base).toContain("white-space: nowrap;");
  });

  it("keeps them themed in OLED, which loses to the dialog rule otherwise", () => {
    const oled = rule('.app-shell[data-theme="oled"] .command-dialog.small .confirm-action-extra button:not(:disabled)');
    expect(oled).toContain("background: #0a1018;");
  });

  it("is the dialog the move passes its Second opinion to", () => {
    expect(app).toContain("extra: moveSecondOpinion");
    expect(appDialogs).toContain('<div className="confirm-action-extra">{extra}</div>');
  });
});

describe("Moment actions go where they say", () => {
  it("finds the scanned project by its folder when its scan root id is missing", () => {
    const projects = [
      { id: 1, name: "Alpha", path: "C:\\Work\\Alpha", scanRootId: null },
      { id: 2, name: "Beta", path: "C:\\Work\\Beta", scanRootId: null }
    ];
    expect(projectsInScan({ rootIds: [7], rootPaths: ["c:/work/alpha/"] }, projects).map((project) => project.id)).toEqual([1]);
    expect(projectsInScan({ rootIds: [7], rootPaths: ["\\\\?\\C:\\Work\\Beta"] }, projects).map((project) => project.id)).toEqual([2]);
    expect(projectsInScan({ rootIds: [7], rootPaths: ["C:\\Work\\Gamma"] }, projects)).toEqual([]);
    // A matching id still counts, once.
    expect(projectsInScan({ rootIds: [3], rootPaths: ["C:\\Work\\Alpha"] }, [{ ...projects[0], scanRootId: 3 }])).toHaveLength(1);
    expect(scanTargetName({ rootIds: [7], rootPaths: ["C:\\Work\\Alpha"] }, projects)).toBe("Alpha");
  });

  it("opens the scanned project from Scan finished, not the Overview", () => {
    expect(app).toContain("const scanned = projectsInScan({ rootIds: [...scan.rootIds], rootPaths: scan.rootPaths }, projects);");
    expect(app).toContain("run: () => openScannedProjectsRef.current(scanned)");
    expect(app).not.toMatch(/projects\.filter\(\(project\) => project\.scanRootId != null && rootIds\.includes/);
  });

  it("clears the stale Backup done offer when the move uses the backup, and opens Recovery at click time", () => {
    expect(app).toContain("backupMomentIdRef.current = showMoment({");
    expect(app.match(/dismissMoment\(backupMomentIdRef\.current\);/g)).toHaveLength(2);
    expect(app).toContain('action: { label: "Open Recovery", run: () => showRecoveryRef.current() }');
  });

  it("opens the added project's own files from Open its files", () => {
    expect(app).not.toContain('run: () => showProjectWorkspace("files")');
    expect(app.match(/run: \(\) => openProjectFilesRef\.current\(addedId\)/g)).toHaveLength(2);
    expect(app).toMatch(/openProjectFilesRef\.current = \(projectId\) => \{\s*if \(selectedProjectId !== projectId\) selectProject\(projectId\);\s*showProjectWorkspace\("files"\);/);
  });
});

describe("Source view shows the literal characters", () => {
  it("turns ligatures off where raw text is read or edited", () => {
    const block = /\n\.source-preview,\n([^{]*)\{([^}]*)\}/.exec(styles);
    expect(block).not.toBeNull();
    const [, selectors, body] = block!;
    for (const selector of [".edit-textarea", ".change-diff-hunk pre", ".recap-hunk pre"]) {
      expect(selectors).toContain(selector);
    }
    expect(selectors).not.toContain("markdown-preview");
    expect(body).toContain("font-variant-ligatures: none;");
    expect(body).toContain('font-feature-settings: "liga" 0, "calt" 0;');
  });
});

describe("Recent file changes at startup", () => {
  it("treats the project list still opening as a wait, not an error", () => {
    expect(recentChangesFailure("Code Hangar is still opening your project list. Try again in a moment.")).toEqual({ kind: "wait", retryMs: RECENT_CHANGES_STARTUP_RETRY_MS });
    expect(recentChangesFailure(new Error("Code Hangar is still opening your project list. Try again in a moment."))).toEqual({ kind: "wait", retryMs: RECENT_CHANGES_STARTUP_RETRY_MS });
    expect(recentChangesFailure("The database is locked.")).toEqual({ kind: "error", message: "The database is locked." });
  });

  it("asks only once the project list is open", () => {
    expect(app).toContain("catalogOpen={inventoryReady}");
    expect(overview).toMatch(/if \(!catalogOpen\) \{\s*setRecentChangesLoading\(true\);\s*setRecentChangesError\(null\);\s*return;/);
    expect(overview).toContain("}, [catalogOpen, recentChangesRetry, showFlow]);");
  });
});

describe("Find projects note when places weren't read fully", () => {
  it("says plainly that only projects may be missing", () => {
    const report = {
      searchedLocations: [
        { scanLimited: true, conversationsMayBeMissing: false },
        { scanLimited: true, conversationsMayBeMissing: false }
      ]
    } as unknown as ProjectDiscoveryReport;
    const note = limitedPlacesNote(report);
    expect(note).toBe("2 places were too big to read fully, so this list may be missing some projects. No conversations are missing from it.");
    expect(note).not.toContain("but no conversations are");
    expect(note).not.toContain("—");
  });
});

describe("Edit text is as tall as Rendered (owner, 8 Nov)", () => {
  it("grows with the text inside the preview surface instead of sitting at the 240px minimum", () => {
    const pane = rule(".preview-surface .change-text-pane");
    expect(pane).toContain("height: auto;");
    expect(pane).toContain("min-height: 100%;");
    const box = rule(".preview-surface .change-text-pane .edit-textarea");
    expect(box).toContain("field-sizing: content;");
    expect(box).toContain("flex: 1 0 auto;");
  });
});
