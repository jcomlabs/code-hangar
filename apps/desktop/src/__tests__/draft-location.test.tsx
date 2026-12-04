// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { draftLocation, draftQuestionName, fileDraftKey, reduceFileDrafts, type FileDraft } from "../fileDrafts";
import { UnsavedDraftsDialog } from "../views/UnsavedDraftsDialog";

vi.mock("../useDialogFocusTrap", () => ({
  useDialogFocusTrap: () => ({ dialogRef: { current: null }, onDialogKeyDown: () => undefined })
}));

const alpha = { id: 17, name: "Alpha", path: "C:\\Projects\\Alpha" };
const beta = { id: 18, name: "Beta", path: "C:\\Projects\\Beta" };
const draft: FileDraft = {
  projectId: 17, nodeId: 9, displayName: "README.md", path: `${alpha.path}\\README.md`,
  projectName: alpha.name, projectPath: alpha.path, baseline: "Before\r\n", text: "Draft\r\n"
};
const noop = () => undefined;

describe("human-readable in-memory draft locations", () => {
  it("keeps a visible copy label and lets narrow draft rows stack identification above actions", () => {
    const html = renderToStaticMarkup(createElement(UnsavedDraftsDialog, {
      drafts: [draft], valueDrafts: [], onClose: noop, onOpen: noop,
      onDiscard: noop, onCopy: noop, onOpenValues: noop, onDiscardValues: noop
    }));
    expect(html).toContain(" Copy text</button>");
    const css = readFileSync(new URL("../styles.css", import.meta.url), "utf8");
    expect(css).toMatch(/@media \(max-width: 600px\)\s*\{\s*\.unsaved-drafts-list li\s*\{\s*flex-wrap: wrap;/);
    expect(css).toMatch(/\.unsaved-drafts-list li > :first-child\s*\{\s*flex-basis: 100%;/);
  });

  it("distinguishes identical names across projects, including after the catalog entry disappears", () => {
    const second = { ...draft, projectId: 18, projectName: beta.name, projectPath: beta.path, path: `${beta.path}\\README.md` };
    const html = renderToStaticMarkup(createElement(UnsavedDraftsDialog, {
      drafts: [draft, second], valueDrafts: [], projects: [], onClose: noop, onOpen: noop,
      onDiscard: noop, onCopy: noop, onOpenValues: noop, onDiscardValues: noop
    }));
    for (const item of [draft, second]) {
      const location = draftLocation(item);
      expect(html).toContain(`aria-label="Open unsaved text: ${location.title}"`);
      expect(html).toContain(`aria-label="Copy unsaved text of ${location.title}"`);
      expect(html).toContain(`aria-label="Discard unsaved text: ${location.title}"`);
      expect(html).toContain(`<small>${location.projectLabel}</small><small>${location.pathLabel}</small>`);
    }
    expect(draftLocation(draft).title).not.toBe(draftLocation(second).title);
  });

  it("distinguishes two README files in one project and overlapping memberships of one path", () => {
    expect(draftLocation(draft).title).not.toBe(draftLocation({ ...draft, nodeId: 10, path: `${alpha.path}\\docs\\README.md` }).title);
    expect(draftLocation(draft).title).not.toBe(draftLocation({ ...draft, projectId: 19, projectName: "Projects", projectPath: "C:\\Projects" }).title);
  });

  it("uses an exact matching catalog project for Values while retaining its own full file path", () => {
    const html = renderToStaticMarkup(createElement(UnsavedDraftsDialog, {
      drafts: [], projects: [beta, alpha], valueDrafts: [
        { projectId: 17, nodeId: 9, displayName: "package.json", path: `${alpha.path}\\package.json`, draftCount: 1, conflictCount: 0 },
        { projectId: 18, nodeId: 9, displayName: "package.json", path: `${beta.path}\\package.json`, draftCount: 1, conflictCount: 0 }
      ], onClose: noop, onOpen: noop, onDiscard: noop, onCopy: noop, onOpenValues: noop, onDiscardValues: noop
    }));
    expect(html).toContain(`Open unsaved values: package.json in Alpha · ${alpha.path} (${alpha.path}\\package.json)`);
    expect(html).toContain(`Open unsaved values: package.json in Beta · ${beta.path} (${beta.path}\\package.json)`);
    expect(draftLocation({ projectId: 17, nodeId: 9, displayName: "README.md" }, beta).projectLabel).toBe("Project 17");
  });

  it("keeps useful ID fallbacks for old records without captured metadata", () => {
    const old = { projectId: 17, nodeId: 9, displayName: "README.md" };
    expect(draftLocation(old).title).toBe("README.md in Project 17 (File 9)");
    expect(draftLocation({ ...old, nodeId: 10 }).title).not.toBe(draftLocation(old).title);
    expect(draftLocation({ ...old, projectId: 18 }).title).not.toBe(draftLocation(old).title);
    expect(draftLocation(old, alpha).projectLabel).toBe(`Alpha · ${alpha.path}`);
  });
});

describe("display metadata does not change draft safety or normalization", () => {
  it("preserves original scope, baseline and metadata when another preview tries to reseed an unsaved draft", () => {
    const key = fileDraftKey(draft.projectId, draft.nodeId);
    let state = reduceFileDrafts({}, { type: "open", file: { ...draft, baseline: "Before\r\n" } });
    state = reduceFileDrafts(state, { type: "change", key, text: "My edit\n" });
    const beforeRefresh = state;
    state = reduceFileDrafts(state, { type: "open", file: { ...draft, baseline: "New external bytes", path: "C:\\renamed\\README.md", projectName: "Renamed" } });
    expect(state).toBe(beforeRefresh);
    expect(state[key]).toMatchObject({ baseline: "Before\r\n", text: "My edit\r\n", path: draft.path, projectName: "Alpha", projectPath: alpha.path });
    state = reduceFileDrafts(state, { type: "applied", key, text: "My edit\r\n" });
    expect(state[key]).toMatchObject({ path: draft.path, projectName: "Alpha", baseline: "My edit\r\n" });
    state = reduceFileDrafts(state, { type: "restored", key, previousApplied: "My edit\r\n", text: "Original\r\n" });
    expect(state[key]).toMatchObject({ path: draft.path, projectName: "Alpha", baseline: "Original\r\n", text: "Original\r\n" });
  });

  it("captures existing preview and exact project metadata without filesystem requests", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
    const source = app.slice(app.indexOf("// Seed only a complete authorized source."), app.indexOf("const", app.indexOf("}, [previewMode, preview, activeDraftKey, activeDraft, dispatchFileDraft, projects]")));
    expect(source).toContain("projects.find((project) => project.id === preview.projectId)");
    expect(source).toContain("path: preview.path");
    expect(source).toContain("projectName: draftProject?.name, projectPath: draftProject?.path");
    expect(source).toContain("baseline: preview.source");
    expect(source).not.toContain("api.");
    expect(app).toContain("valueDrafts={valueDrafts} projects={projects}");
    // Both discard questions name the file once, with its project (draftQuestionName).
    expect((app.match(/draftQuestionName\(draft, projects.find\(\(project\) => project.id === draft.projectId\)\)/g) ?? [])).toHaveLength(2);
  });

  it("says the project folder once in a discard question", () => {
    expect(draftQuestionName(draft)).toBe(`README.md in Alpha (${alpha.path}\\README.md)`);
    expect(draftQuestionName(draft).split(alpha.path)).toHaveLength(2);
    // Still tells two projects' copies of one path apart, and keeps the fallback for old records.
    expect(draftQuestionName({ ...draft, projectId: 19, projectName: "Projects", projectPath: "C:\\Projects" })).not.toBe(draftQuestionName(draft));
    expect(draftQuestionName({ projectId: 17, nodeId: 9, displayName: "README.md" })).toBe("README.md in Project 17 (File 9)");
    expect(draftQuestionName({ projectId: 17, nodeId: 9, displayName: "package.json", path: `${alpha.path}\\package.json` }, alpha)).toBe(`package.json in Alpha (${alpha.path}\\package.json)`);
  });
});
