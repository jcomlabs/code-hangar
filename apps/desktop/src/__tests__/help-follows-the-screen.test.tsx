// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { BEGINNER_HELP } from "../BeginnerHelp";
import { viewerExitQuestion, viewerPathKey } from "../standalone/standaloneRouting";
import { INITIAL_VIEWER_STATE, viewerReducer, viewerUnkeptCount, viewerUnkeptNames, type ViewerAction } from "../standalone/standaloneSession";
import type { SessionChangeSet } from "../types";
import { CommentsPanel } from "../views/CommentsPanel";
import { coverageLabelSentence, RecapChangeSet } from "../views/RecapView";
import { VIEWER_COPY } from "../views/StandaloneDocumentView";

/**
 * From a live walk of the real app: several "?" explained another screen
 * (Overview showed Code Hangar's list, Links in the open file the general File
 * links panel), some headings had none, the Files that link here help promised
 * a list that the pane showed as "Not checked yet", What changed printed a raw
 * "Technical label:" line, and closing Viewer counted files instead of naming them.
 */
const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
const homeViews = read("../views/ProjectHomeViews.tsx");
const inspector = read("../views/InspectorView.tsx");
const viewer = read("../views/StandaloneDocumentView.tsx");
const system = read("../views/SettingsSystemView.tsx");
const settings = read("../views/SettingsView.tsx");
const overview = read("../views/OverviewView.tsx");
const organize = read("../views/OrganizeView.tsx");
const pane = read("../views/project-center/PreviewPane.tsx");

describe("each screen gets its own help", () => {
  it("adds entries for the screens and sections that borrowed another's", () => {
    for (const [concept, title] of [
      ["overview", "Overview"],
      ["storageOverview", "Storage overview"],
      ["linksInOpenFile", "Links in the open file"],
      ["viewer", "Viewer"],
      ["technicalDetails", "Technical details"],
      ["systemVersion", "This version"],
      ["windowsIntegration", "Windows and File Explorer"],
      ["speedAndPcUse", "Speed and PC use"],
      ["supportFile", "Support file and word list"]
    ] as const) {
      expect(BEGINNER_HELP[concept].title).toBe(title);
      expect(BEGINNER_HELP[concept].paragraphs).toHaveLength(2);
      expect(BEGINNER_HELP[concept].paragraphs.join(" ")).not.toContain("\u2014");
    }
  });

  it("names only labels that are on the screen it explains", () => {
    const labelsOn = (source: string, labels: readonly string[]) => {
      for (const label of labels) expect(source, label).toContain(label);
    };
    labelsOn(overview, ["New AI work to review", "Recent file changes", "Largest projects", "Scan status"]);
    labelsOn(organize, ["Model files", "Projects by location", "Find model files"]);
    labelsOn(inspector, ["<dt>Status</dt>", "<dt>Node ID</dt>", "<dt>Preview limit</dt>", "<dt>Cut short</dt>", "<dt>Contents shown</dt>", "<dt>System error</dt>", "<dt>In use</dt>"]);
    labelsOn(system, ["<dt>Version</dt>", "<dt>File changes</dt>", "<dt>Internet</dt>", "<dt>Other programs</dt>", "<dt>Private files</dt>", "Technical details",
      "Offer Code Hangar for Markdown files", "Add to the right-click menu", "Start quietly with Windows", "Default Apps", "Check this PC"]);
    labelsOn(settings, ["Words Code Hangar uses"]);
    labelsOn(viewer, ["\"Edit text\"", "Viewer: {title}"]);
    labelsOn(pane, ["Review change"]);
    labelsOn(homeViews, ["Links and files to check", "Links in the open file"]);
  });

  it("puts each new \"?\" on its heading", () => {
    expect(homeViews).toContain('<h3>Links in the open file</h3><ConceptHelp concept="linksInOpenFile" />');
    expect(homeViews).toContain('<h2>{project.name}</h2>\n          <ConceptHelp concept="context" />');
    expect(homeViews).toContain('connectorBuild={connectorBuild} showHelp scope="project" />');
    expect(inspector).toContain('<ConceptHelp concept="technicalDetails" />');
    expect(viewer).toContain('<strong>Viewer: {title}</strong><ConceptHelp concept="viewer" />');
    for (const concept of ["systemVersion", "windowsIntegration", "speedAndPcUse", "supportFile"]) expect(system).toContain(`<ConceptHelp concept="${concept}" />`);
  });

  it("gives Comments a \"?\" only where nothing around it has one", () => {
    const withHelp = renderToStaticMarkup(createElement(CommentsPanel, { nodeId: 1, connectorBuild: false, showHelp: true }));
    expect(withHelp).toContain("What is this? File comments");
    const without = renderToStaticMarkup(createElement(CommentsPanel, { nodeId: 1, connectorBuild: false }));
    expect(without).not.toContain("What is this?");
    // The Inspector's File comments summary already has its own.
    expect(inspector).toContain('<ConceptHelp concept="fileComments" />');
  });
});

describe("help says what the screen does", () => {
  it("Files that link here says when it is checked, not that it fills in on its own", () => {
    const text = BEGINNER_HELP.linksHere.paragraphs.join(" ");
    expect(text).not.toContain("fills in when the file opens");
    expect(text).toContain("Press Check what links here to fill it in");
    expect(inspector).toContain("Check what links here");
  });

  it("What changed says the coverage as a sentence, never a raw technical label", () => {
    expect(coverageLabelSentence("Some sources couldn't be read")).toBe("“Some sources couldn’t be read” means the list may be missing changes.");
    expect(coverageLabelSentence("All sources read")).toBe("“All sources read” means every source could be opened.");
    expect(coverageLabelSentence("Something new")).toBe("What Code Hangar could read: Something new.");
    const changeSet = {
      path: "a", sourceKind: "Claude", files: [], editCount: 0, addedLines: 0, removedLines: 0, redactedCount: 0, omittedRecords: 0,
      coverage: { level: "partial", label: "Some sources couldn't be read", note: "This list may be missing changes." }
    } as unknown as SessionChangeSet;
    const html = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet }));
    expect(html).not.toContain("Technical label");
    expect(html).toContain("means the list may be missing changes.");
    // Nothing found: no "found changes" beside the 0, and no "Open a file above" with no file.
    expect(html).not.toContain("found changes");
    expect(html).not.toContain("Open a file above");
    expect(html).toContain("found no changes in what it could read");
    const found = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: { ...changeSet, editCount: 2, files: [{ path: "a.md", edits: [] }] } as unknown as SessionChangeSet }));
    expect(found).toContain("Code Hangar found changes, but");
    // The evidence "?" says the same thing in the same words.
    expect(BEGINNER_HELP.evidence.paragraphs[1]).toContain("“Some sources couldn’t be read” means the list may be missing changes");
  });
});

describe("closing in Viewer names the file", () => {
  const A = "C:\\notes\\vclose.md";
  const B = "C:\\notes\\plan.md";
  function twoEdited() {
    return [
      { type: "openFile", path: A, resolved: true, seq: 1 },
      { type: "openFile", path: B, resolved: true, seq: 2 },
      { type: "draftStart", key: viewerPathKey(A), baseline: "a\n", baselineHash: "h-a" },
      { type: "draftChange", key: viewerPathKey(A), text: "a typed\n" },
      { type: "draftStart", key: viewerPathKey(B), baseline: "b\n", baselineHash: "h-b" },
      { type: "draftChange", key: viewerPathKey(B), text: "b typed\n" }
    ].reduce((state, action) => viewerReducer(state, action as ViewerAction), INITIAL_VIEWER_STATE);
  }

  it("closing one tab names it, whether its changes were kept as a draft or not", () => {
    expect(VIEWER_COPY.closeQuestion("vclose.md")).toContain("Close vclose.md?");
    expect(VIEWER_COPY.discardQuestion("vclose.md")).toContain("vclose.md");
    expect(viewer).toContain("requestConfirm(saved ? VIEWER_COPY.closeQuestion(target.name) : VIEWER_COPY.discardQuestion(target.name)");
  });

  it("closing Viewer names every file whose changes aren't kept, in tab order", () => {
    let state = twoEdited();
    expect(viewerUnkeptNames(state)).toEqual(["vclose.md", "plan.md"]);
    expect(viewerExitQuestion(viewerUnkeptCount(state), viewerUnkeptNames(state))).toBe("Close Viewer and discard your unsaved changes to vclose.md and plan.md? The files on disk stay as they are.");
    // A change kept as a draft isn't lost by closing, so it isn't named.
    state = viewerReducer(state, { type: "draftKept", key: viewerPathKey(A), text: "a typed\n" });
    expect(viewerUnkeptNames(state)).toEqual(["plan.md"]);
    expect(viewerExitQuestion(1, ["plan.md"])).toBe("Close Viewer and discard your unsaved changes to plan.md? The file on disk stays as it is.");
    expect(viewerExitQuestion(5, ["a.md", "b.md", "c.md", "d.md", "e.md"])).toBe("Close Viewer and discard your unsaved changes to a.md, b.md, c.md and 2 more files? The files on disk stay as they are.");
    // Without names (or names that don't match the count) it still counts.
    expect(viewerExitQuestion(2)).toBe("Close Viewer and discard your unsaved changes to 2 files? The files on disk stay as they are.");
  });
});
