// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { ProjectVersionsSummary } from "../types";
import {
  PREVIOUS_VERSIONS_HINT_AT,
  PREVIOUS_VERSIONS_PAGE,
  previousVersionsCleanupHint,
  previousVersionsCountLabel
} from "../views/project-center/PreviousVersions";
import {
  PROJECT_VERSIONS_CARD_TITLE,
  ProjectVersionsCard,
  projectVersionsBusyLine,
  projectVersionsCardLine,
  projectVersionsDeleteQuestion,
  projectVersionsResultLine
} from "../views/ProjectVersionsCard";

const previousVersionsSource = readFileSync(new URL("../views/project-center/PreviousVersions.tsx", import.meta.url), "utf8");
const settingsSource = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8");
const apiSource = readFileSync(new URL("../api.ts", import.meta.url), "utf8");
const previewPaneSource = readFileSync(new URL("../views/project-center/PreviewPane.tsx", import.meta.url), "utf8");
const viewerSource = readFileSync(new URL("../views/StandaloneDocumentView.tsx", import.meta.url), "utf8");

function decode(html: string): string {
  return html.replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}

const noBackend = {
  projectVersionsSummary: () => { throw new Error("no backend call expected"); },
  deleteProjectVersions: () => { throw new Error("no backend call expected"); }
};

const summary: ProjectVersionsSummary = {
  files: 3,
  versions: 26,
  bytes: 4096,
  filesOverHint: 1,
  hintAt: 20,
  projects: [
    { projectId: 7, name: "notes-app", path: "C:\\Work\\notes-app", files: 2, versions: 24, bytes: 3072, oldestAt: "2026-01-01T00:00:00+00:00", filesOverHint: 1 },
    { projectId: 9, name: "site", path: "C:\\Work\\site", files: 1, versions: 2, bytes: 1024, oldestAt: null, filesOverHint: 0 }
  ]
};

describe("previous versions of project files: no limit, a gentle hint past 20", () => {
  it("lists every version a page at a time instead of the newest 20", () => {
    expect(previousVersionsSource).not.toContain("api.editSnapshotsForNode(nodeId, 20)");
    expect(previousVersionsSource).toContain("api.editSnapshotsForNode(nodeId, PREVIOUS_VERSIONS_PAGE)");
    expect(previousVersionsSource).toContain("api.editSnapshotsForNode(nodeId, PREVIOUS_VERSIONS_PAGE, oldest.id)");
    expect(previousVersionsSource).toContain("Show older versions");
    expect(PREVIOUS_VERSIONS_PAGE).toBeGreaterThan(PREVIOUS_VERSIONS_HINT_AT);
    expect(apiSource).toContain('"edit_snapshots_for_node", { nodeId, limit, beforeId: beforeId ?? null }');
  });

  it("suggests cleaning up in Settings only past 20 versions", () => {
    expect(PREVIOUS_VERSIONS_HINT_AT).toBe(20);
    expect(previousVersionsCleanupHint(20, false)).toBeNull();
    const hint = previousVersionsCleanupHint(21, false);
    expect(hint).toContain("more than 20 previous versions");
    expect(hint).toContain("keeps them all");
    expect(hint).toContain("Settings › Project folders");
    expect(previousVersionsCleanupHint(5, true)).not.toBeNull();
  });

  it("counts what is loaded and says when there are more", () => {
    expect(previousVersionsCountLabel(true, 0, false)).toBe("Loading…");
    expect(previousVersionsCountLabel(false, 0, false)).toBe("None yet");
    expect(previousVersionsCountLabel(false, 12, false)).toBe("12 saved");
    expect(previousVersionsCountLabel(false, 100, true)).toBe("100+ saved");
  });
});

describe("Settings › previous versions of project files", () => {
  it("is shown in Project folders", () => {
    expect(settingsSource).toContain("<ProjectVersionsCard />");
  });

  it("says how many there are, how much space they use and that there is no limit", () => {
    expect(projectVersionsCardLine(summary)).toBe("3 files · 26 versions · 4.0 KB. Code Hangar keeps a copy of a project file each time you save a change to it, so you can go back. It keeps them all, with no limit, in its data folder.");
    expect(projectVersionsBusyLine(summary)).toBe("1 file has more than 20 previous versions. You can delete older ones below.");
    expect(projectVersionsBusyLine({ filesOverHint: 0, hintAt: 20 })).toBeNull();
  });

  it("asks before deleting and says project files stay as they are", () => {
    expect(projectVersionsDeleteQuestion(null, 90)).toBe("Delete previous versions in all your projects saved more than 90 days ago? This can't be undone. Your project files stay as they are, and newer versions are kept.");
    expect(projectVersionsDeleteQuestion("site", null, 2)).toBe("Delete all 2 previous versions of site? This can't be undone. Your project files stay as they are, and newer versions are kept.");
    expect(projectVersionsResultLine({ removed: 2, removedBytes: 2048, kept: 0, message: "Deleted 2 previous versions. Your project files weren't touched." })).toBe("Deleted 2 previous versions. Your project files weren't touched. Freed about 2.0 KB.");
  });

  it("renders the count, each project and one guarded delete button", () => {
    const html = decode(renderToStaticMarkup(createElement(ProjectVersionsCard, { api: noBackend, initialSummary: summary })));
    expect(html).toContain(PROJECT_VERSIONS_CARD_TITLE);
    expect(html).toContain("notes-app");
    expect(html).toContain("24 versions of 2 files");
    expect(html).toContain("Delete versions…");
    expect(html).toContain("All projects");
    // Deleting every version at once is offered for one chosen project only.
    expect(html).not.toContain("Any time (all versions)");
  });

  it("is hidden when there are no previous versions", () => {
    const html = renderToStaticMarkup(createElement(ProjectVersionsCard, { api: noBackend, initialSummary: { ...summary, files: 0, versions: 0, bytes: 0, filesOverHint: 0, projects: [] } }));
    expect(html).toBe("");
  });

  it("opens its confirmation on Cancel, as a labelled group, never on Delete (UI-7)", () => {
    const html = renderToStaticMarkup(createElement(ProjectVersionsCard, { api: noBackend, initialSummary: summary, initialConfirming: true }));
    expect(html).toContain('role="group"');
    expect(html).toContain('aria-label="Delete previous versions"');
    expect(html).toMatch(/aria-describedby="([^"]+)"[\s\S]*<p id="\1">/);
    expect(html).not.toContain("alertdialog");
    expect(html).toMatch(/<button type="button" autofocus=""[^>]*>Cancel<\/button>/);
    expect(html.match(/autofocus=""/g)).toHaveLength(1);
    expect(html).not.toContain("Delete versions…");
  });
});

describe("Viewer edits are kept as drafts, so the edit pane says so", () => {
  it("tells Viewer users their changes survive closing, and project users that theirs don't", () => {
    expect(previewPaneSource).toContain("{editor.draftNote ?? \"Your changes are kept while you move around Code Hangar");
    expect(viewerSource).toContain("draftNote: mutationAvailable ? VIEWER_COPY.draftNote : VIEWER_COPY.draftNoteNotKept");
    expect(viewerSource).toContain("so they're kept if you close Code Hangar");
    expect(viewerSource).toContain('dispatch({ type: "draftKept", key, text });');
  });
});
