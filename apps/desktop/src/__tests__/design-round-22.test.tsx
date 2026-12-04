import { describe, expect, it, vi } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { fixtureApi } from "../fixtures";
import { alreadyBrokenCountLabel, alreadyBrokenKind, alreadyBrokenNote, alreadyBrokenTitle, dependentSentence, formatDependentRow } from "../ui";
import { CHECK_IN_USE_CHECKING_REASON, CHECK_IN_USE_CHECK_FAILED_REASON, CHECK_IN_USE_OFF_REASON, checkInUseOffReason } from "../disabledReasons";
import { InspectorActionButton } from "../views/InspectorView";
import { projectPickerOptionValue, resolveProjectPickerInput } from "../documentSearch";
import { EXAMPLES_HIDDEN_NO_PROJECTS_TEXT } from "../projectVisibility";
import { RecapChangeSet, SAVED_REVIEW_COVERAGE, SAVED_REVIEW_INCOMPLETE, editOrigin, friendlyConfidence, friendlyEditSource, recapCoverageAtTop } from "../views/RecapView";
import { RecapAiLayer } from "../views/RecapAiLayer";
import {
  DEFAULT_STARTUP_PREFERENCES,
  SIDEBAR_HIDDEN_FOR_DOCUMENT_NOTE,
  documentOpenHidesSidebar,
  documentOpenLayout,
  normalizeStartupPreferences,
  projectInspectorAutoCollapses,
  projectInspectorCollapsedForLayout,
  projectSidebarCollapsedForLayout,
  statusWithSidebarNote,
  type PrimaryView,
  type ProjectView
} from "../workspaceRoute";
import type { DanglingAfter, SessionChangeSet } from "../types";

// Design round of 27 Nov 2026: the follow-ups from .local/revisao-fable/21v and the two
// owner-approved design changes (What changed shows the change first; the side bars when
// a document opens).

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
const app = read("../App.tsx");

const row = (dependencyKind: string, path = "README.md", missingPath = "missing-note.md"): DanglingAfter => ({
  referrerNodeId: 1, path, missingPath, confidence: "High", projectId: 1, projectName: "docs", dependencyKind, crossProject: false
} as DanglingAfter);

describe("M1. each problem inside the checked files is worded for what it is", () => {
  it("says 'isn't there now' only when the target really is missing", () => {
    expect(dependentSentence(row("unresolved_markdown_link"))).toBe("README.md links to missing-note.md, which isn't there now.");
    expect(dependentSentence(row("missing_model_reference", "flow.json", "m.safetensors"))).toBe("flow.json links to m.safetensors, which isn't there now.");
    expect(dependentSentence(row("ambiguous_markdown_link", "README.md", "shared.md"))).toBe("README.md links to shared.md, which matches more than one file.");
    expect(dependentSentence(row("ambiguous_model_reference", "flow.json", "m.safetensors"))).toBe("flow.json links to m.safetensors, which matches more than one file.");
    // An unreadable workflow's target is the workflow itself: never "big.json links to big.json".
    expect(dependentSentence(row("workflow_unparsed", "workflows/big.json", "workflows/big.json"))).toBe("Code Hangar couldn't read the links in workflows/big.json.");
    expect(dependentSentence(row("workflow_parse_error", "workflows/bad.json", "workflows/bad.json"))).toBe("Code Hangar couldn't read the links in workflows/bad.json.");
    expect(dependentSentence(row("something_new"))).not.toContain("isn't there now");
    expect(alreadyBrokenKind(row("workflow_unparsed"))).toBe("unreadable");
  });

  it("the row and the note say the same thing", () => {
    expect(formatDependentRow(row("workflow_unparsed", "workflows/big.json", "workflows/big.json")).primary).toBe("workflows/big.json");
    expect(formatDependentRow(row("ambiguous_markdown_link", "README.md", "shared.md")).segments).toContainEqual({ text: "matches more than one file", tone: "tag" });
    expect(alreadyBrokenNote([row("unresolved_markdown_link")])).toBe("README.md links to missing-note.md, which isn't there now. It's broken already, so cleaning up doesn't change it.");
    expect(alreadyBrokenNote([row("workflow_unparsed", "big.json", "big.json")])).not.toContain("broken already");
    expect(alreadyBrokenNote([row("unresolved_markdown_link"), row("unresolved_markdown_link", "a.md", "b.md")])).toContain("isn't there now");
    expect(alreadyBrokenNote([row("unresolved_markdown_link"), row("ambiguous_markdown_link")])).not.toContain("Each file links to a file that isn't there now");
  });

  it("the truncation note under both lists no longer says 'would break'", () => {
    const review = read("../views/ReviewImpactView.tsx");
    expect(review).toContain("…and more. Not all links are shown.");
    expect(review).not.toContain("Not all files that would break are shown.");
  });
});

describe("M2. a disabled item's reason reaches keyboard and screen-reader users", () => {
  it("an Explore this file button stays focusable, says unavailable and why, and does nothing", () => {
    const onActivate = vi.fn();
    const html = renderToStaticMarkup(createElement(InspectorActionButton, {
      offReason: "Off until a file is open here.", onActivate, help: (reason: string | null) => reason ?? "Look for duplicates.", children: "Find duplicate files"
    }));
    expect(html).toContain('aria-disabled="true"');
    expect(html).not.toMatch(/\sdisabled=""/);
    const id = /aria-describedby="([^"]+)"/.exec(html)?.[1];
    expect(html).toContain(`id="${id}" hidden="" style="display:none">Off until a file is open here.</span>`);
    expect(html).toContain('data-help="Off until a file is open here."');
    const on = renderToStaticMarkup(createElement(InspectorActionButton, { offReason: null, onActivate, help: () => "Look for duplicates.", children: "Find duplicate files" }));
    expect(on).not.toContain("aria-disabled");
    expect(on).not.toContain("aria-describedby");
  });

  it("the context menu reaches off items with the arrow keys, and Recovery's Restore buttons point to their reason", () => {
    const menu = read("../ContextMenu.tsx");
    expect(menu).not.toContain("button:not(:disabled)");
    expect(menu).toContain("if (item.disabled) return;");
    const recovery = read("../views/RecoveryView.tsx");
    expect(recovery).toContain('{ "aria-disabled": true as const, "aria-describedby": restoreReasonId }');
    expect(recovery.match(/\{\.\.\.restoreOffProps\}/g)).toHaveLength(4);
    expect(recovery).not.toContain("disabled={!canRestore}");
    // The look stays the same: each off style also matches aria-disabled, in light and OLED.
    const css = read("../styles.css");
    for (const selector of [
      '.context-menu button[aria-disabled="true"]',
      '.inspector-action-grid button[aria-disabled="true"]',
      '.secondary-button[aria-disabled="true"]',
      '.app-shell[data-theme="oled"] .inspector-action-grid button[aria-disabled="true"]'
    ]) expect(css).toContain(selector);
  });
});

describe("M4. Check if in use gives the true reason for each state", () => {
  it("still checking, couldn't check, and no file actions in this version", () => {
    expect(checkInUseOffReason(false, "checking")).toBe(CHECK_IN_USE_CHECKING_REASON);
    expect(checkInUseOffReason(true, "checking")).toBe(CHECK_IN_USE_CHECKING_REASON);
    expect(checkInUseOffReason(false, "unavailable")).toBe(CHECK_IN_USE_CHECK_FAILED_REASON);
    expect(CHECK_IN_USE_CHECK_FAILED_REASON).toContain("Close and reopen Code Hangar");
    expect(CHECK_IN_USE_CHECK_FAILED_REASON).not.toContain("can't back up");
    expect(checkInUseOffReason(false, "ready")).toBe(CHECK_IN_USE_OFF_REASON);
    expect(checkInUseOffReason(true, "ready")).toBeNull();
  });
});

describe("L1. an example project's name goes in the search project box", () => {
  it("puts the name, not fixture://, and the search still finds the example's docs", async () => {
    const projects = await fixtureApi.projectsList();
    const example = projects.find((project) => project.source === "fixture")!;
    const value = projectPickerOptionValue(example);
    expect(value).toBe(`${example.name} (example)`);
    expect(value).not.toContain("fixture://");
    expect(projectPickerOptionValue({ name: "Real", path: "C:\\Work\\real", source: "local" })).toBe("C:\\Work\\real");
    const resolution = resolveProjectPickerInput(projects, value);
    expect(resolution.kind).toBe("resolved");
    expect(resolution.project?.id).toBe(example.id);
    const result = await fixtureApi.searchDocuments({ query: "the", projectId: resolution.project!.id, includeFixtureProjects: true });
    expect(result.hits.length).toBeGreaterThan(0);
    expect(result.hits.every((hit) => hit.projectId === example.id)).toBe(true);
    expect(read("../views/DiscoverView.tsx")).toContain("value={projectPickerOptionValue(project)}");
  });

  it("an example whose name a project of the person's own also has can still be picked (22v L5)", async () => {
    const projects = await fixtureApi.projectsList();
    const example = projects.find((project) => project.source === "fixture")!;
    const twin = { ...example, id: 9999, source: "local", path: `C:\\Work\\${example.name}` };
    const both = [...projects, twin];
    const pickedExample = resolveProjectPickerInput(both, projectPickerOptionValue(example));
    expect(pickedExample.kind).toBe("resolved");
    expect(pickedExample.project?.id).toBe(example.id);
    const pickedTwin = resolveProjectPickerInput(both, projectPickerOptionValue(twin));
    expect(pickedTwin.kind).toBe("resolved");
    expect(pickedTwin.project?.id).toBe(9999);
    // Typing the bare name with two such projects still asks which one, never guesses.
    expect(resolveProjectPickerInput(both, example.name).kind).toBe("ambiguous");
    const result = await fixtureApi.searchDocuments({ query: "the", projectId: pickedExample.project!.id, includeFixtureProjects: true });
    expect(result.hits.length).toBeGreaterThan(0);
  });
});

describe("lows", () => {
  it("the status line at start doesn't describe hidden examples as listed", () => {
    expect(app).toContain("shouldShowDemoProjects(loadedProjects, showDemoProjectsRef.current)");
    expect(EXAMPLES_HIDDEN_NO_PROJECTS_TEXT).toContain("hidden");
  });

  it("the tutorial names both comment areas, and the example secret is made up without 'fixture'", () => {
    expect(read("../views/CoreWorkflowTutorials.ts")).toContain("Project comments on Project docs, or File comments in the Details panel");
    const fixtures = read("../fixtures.ts");
    expect(fixtures).not.toContain("sk-FIXTURE");
    expect(fixtures).toContain("api_key=sk-EXAMPLE-made-up-0000");
  });
});

// ---------------------------------------------------------------------------------------
// Part 2. What changed: the change first
// ---------------------------------------------------------------------------------------

const changeSet = (level: string, files = 1): SessionChangeSet => ({
  path: "combined", sourceKind: "Claude",
  files: Array.from({ length: files }, (_, index) => ({
    path: `docs/file-${index}.md`, addedLines: 1, removedLines: 0,
    edits: [{ source: "Claude", summary: "Edit", addedLines: 1, removedLines: 0, request: "Fix the README", hunks: [{ header: "@@ -1 +1 @@", lines: [{ kind: "added", content: "new line", newLine: 1 }] }] }]
  })),
  editCount: files, addedLines: files, removedLines: 0, redactedCount: 0, omittedRecords: 0, parsedRecords: 1,
  coverage: { level, label: level === "full" ? "All sources read" : "Some sources couldn't be read", note: "Note." }
} as unknown as SessionChangeSet);

function positions(html: string) {
  return {
    sourcesCard: html.indexOf('class="recap-coverage'),
    chips: html.indexOf('class="recap-metrics"'),
    files: html.indexOf("Files and exact lines"),
    empty: html.indexOf("No file edits were recorded"),
    whatThisMeans: html.indexOf("What this means"),
    ai: html.indexOf("AI-PANEL")
  };
}

describe("Part 2. What changed shows the counts and files first", () => {
  it("with every source read: chips, files, then What this means and All sources read", () => {
    const html = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: changeSet("full") }));
    const at = positions(html);
    expect(at.chips).toBeGreaterThanOrEqual(0);
    expect(at.chips).toBeLessThan(at.files);
    expect(at.files).toBeLessThan(at.whatThisMeans);
    expect(at.whatThisMeans).toBeLessThan(at.sourcesCard);
    expect(html).toContain("All sources read");
    expect(html).toContain("How Code Hangar worked this out");
    expect(html).toContain("Open a file above to see the request and the exact lines.");
    expect(html).not.toContain("Open a file below");
  });

  it("when something couldn't be read, the warning stays above the counts and the files", () => {
    for (const level of ["partial", "direct_edits", "none", "something_new"]) {
      expect(recapCoverageAtTop(level)).toBe(true);
      const html = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: changeSet(level) }));
      const at = positions(html);
      expect(at.sourcesCard, level).toBeLessThan(at.chips);
      expect(at.chips, level).toBeLessThan(at.files);
      expect(at.files, level).toBeLessThan(at.whatThisMeans);
    }
    expect(recapCoverageAtTop("full")).toBe(false);
  });

  it("keeps the empty state, and puts the AI row between the counts and the files", () => {
    const empty = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: changeSet("none", 0) }));
    const e = positions(empty);
    expect(e.sourcesCard).toBeLessThan(e.chips);
    expect(e.chips).toBeLessThan(e.empty);
    expect(e.empty).toBeLessThan(e.whatThisMeans);
    const withAi = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: changeSet("full"), aiPanel: createElement("div", null, "AI-PANEL") }));
    const a = positions(withAi);
    expect(a.chips).toBeLessThan(a.ai);
    expect(a.ai).toBeLessThan(a.files);
  });

  it("Explain these changes with AI starts as one closed row above the files", () => {
    const html = renderToStaticMarkup(createElement(RecapAiLayer, {
      projectId: 1, sessionPaths: [], sourceMode: "combined", changeSet: changeSet("full")
    } as never));
    expect(html).toContain("Explain these changes with AI");
    expect(html).toMatch(/class="recap-ai-toggle" aria-expanded="false"/);
    expect(html).not.toContain("recap-ai-body");
    const at = { chips: html.indexOf('class="recap-metrics"'), ai: html.indexOf("recap-ai-guide"), files: html.indexOf("Files and exact lines") };
    expect(at.chips).toBeLessThan(at.ai);
    expect(at.ai).toBeLessThan(at.files);
    // Once opened, What changed keeps it open for the visit.
    const open = renderToStaticMarkup(createElement(RecapAiLayer, {
      projectId: 1, sessionPaths: [], sourceMode: "combined", changeSet: changeSet("full"), aiPanelOpen: true
    } as never));
    expect(open).toMatch(/aria-expanded="true"/);
    expect(read("../views/RecapView.tsx")).toContain("aiPanelOpen={aiPanelOpen}");
  });
});

// ---------------------------------------------------------------------------------------
// Part 3. When you open a document
// ---------------------------------------------------------------------------------------

/** The sidebar rule before this round, copied as it was, to prove the default equals it. */
function sidebarBefore(primaryView: PrimaryView, projectView: ProjectView, manual: boolean, focus: boolean, compact: boolean) {
  if (manual) return true;
  if (!focus) return false;
  if (primaryView === "review") return true;
  return primaryView === "project" && (compact || projectView === "files");
}
function inspectorBefore(primaryView: PrimaryView, projectView: ProjectView, manual: boolean, expanded: boolean, compact: boolean) {
  if (primaryView === "review") return true;
  if (primaryView !== "project") return false;
  const autoCollapse = compact || ["recap", "space", "connections", "sessions"].includes(projectView);
  return manual || (autoCollapse && !expanded);
}

const PRIMARY: PrimaryView[] = ["project", "overview", "discover", "review", "recovery", "settings"];
const PROJECT: ProjectView[] = ["context", "recap", "files", "space", "connections", "sessions"];
const BOOLS = [false, true];

describe("Part 3. the side bars when a document opens", () => {
  it("the defaults reproduce the behaviour before the setting, in every state", () => {
    for (const primary of PRIMARY) for (const view of PROJECT) for (const a of BOOLS) for (const b of BOOLS) for (const c of BOOLS) {
      expect(projectSidebarCollapsedForLayout(primary, view, a, b, c)).toBe(sidebarBefore(primary, view, a, b, c));
      expect(projectSidebarCollapsedForLayout(primary, view, a, b, c, "hide")).toBe(sidebarBefore(primary, view, a, b, c));
      expect(projectInspectorCollapsedForLayout(primary, view, a, b, c)).toBe(inspectorBefore(primary, view, a, b, c));
      expect(projectInspectorCollapsedForLayout(primary, view, a, b, c, false)).toBe(inspectorBefore(primary, view, a, b, c));
    }
    expect(DEFAULT_STARTUP_PREFERENCES).toMatchObject({ documentSidebar: "hide", documentDetails: "keep" });
    expect(documentOpenLayout(DEFAULT_STARTUP_PREFERENCES)).toEqual({ sidebarHidesInFiles: true, closeDetails: false });
  });

  it("Leave it as it is keeps the sidebar in Files; everything else stays as before", () => {
    expect(projectSidebarCollapsedForLayout("project", "files", false, true, false, "keep")).toBe(false);
    expect(projectSidebarCollapsedForLayout("project", "files", false, true, false, "hide")).toBe(true);
    // A cramped window, Review & clean and a manual hide still hide it.
    expect(projectSidebarCollapsedForLayout("project", "files", false, true, true, "keep")).toBe(true);
    expect(projectSidebarCollapsedForLayout("review", "context", false, true, false, "keep")).toBe(true);
    expect(projectSidebarCollapsedForLayout("project", "files", true, false, false, "keep")).toBe(true);
  });

  it("Close it closes the Details panel only when a document opens, until the person shows it again (22v M4)", () => {
    // Opening a document sets the flag; the Files view alone doesn't close anything.
    expect(projectInspectorCollapsedForLayout("project", "files", false, false, false, true)).toBe(true);
    expect(projectInspectorCollapsedForLayout("project", "files", false, false, false, false)).toBe(false);
    expect(projectInspectorCollapsedForLayout("project", "context", false, false, false, true)).toBe(false);
    // Files is not an auto-collapsing view any more, so a hand hide goes to paneCollapsed
    // (what "As I left it" saves), as in any other non-wide view.
    expect(projectInspectorAutoCollapses("files", false)).toBe(false);
    expect(documentOpenLayout({ documentSidebar: "keep", documentDetails: "close" })).toEqual({ sidebarHidesInFiles: false, closeDetails: true });
    // App: only the openers set the flag, and showing the panel clears it.
    expect(app).toContain("const [detailsClosedForDocument, setDetailsClosedForDocument] = useState(false);");
    expect(app.match(/setDetailsClosedForDocument\(true\)/g)).toHaveLength(1);
    expect(app).toMatch(/const applyDocumentOpenLayout = useCallback\(\(\) => \{\s*if \(documentOpenLayout\(startupPreferencesRef\.current\)\.closeDetails\) \{\s*setDetailsClosedForDocument\(true\);/);
    expect(app).toMatch(/setProjectInspectorExpanded\(true\);\s*setDetailsClosedForDocument\(false\);/);
    // Narrow windows still win, and each row's help says so.
    expect(projectSidebarCollapsedForLayout("project", "files", false, true, true, "keep")).toBe(true);
    const settings = read("../views/SettingsView.tsx");
    expect(settings).toContain("In a narrow window Code Hangar still hides it so the text fits.");
    expect(settings).toContain("When the window is too narrow for both side bars, Code Hangar still hides it so the text fits.");
  });

  it("older saved preferences load with the defaults; bad values fall back", () => {
    expect(normalizeStartupPreferences({ destination: "overview", leftPane: "open", rightPane: "remember" })).toEqual(DEFAULT_STARTUP_PREFERENCES);
    expect(normalizeStartupPreferences({ ...DEFAULT_STARTUP_PREFERENCES, documentSidebar: "keep", documentDetails: "close" }))
      .toMatchObject({ documentSidebar: "keep", documentDetails: "close" });
    expect(normalizeStartupPreferences({ ...DEFAULT_STARTUP_PREFERENCES, documentSidebar: "x", documentDetails: 3 }))
      .toMatchObject({ documentSidebar: "hide", documentDetails: "keep" });
  });

  it("every path that opens a document goes through applyDocumentOpenLayout, and the layout reads the choices", () => {
    const body = (name: string) => {
      const head = `const ${name} = useCallback`;
      const start = app.indexOf(head);
      return app.slice(start, app.indexOf("useCallback", start + head.length));
    };
    for (const name of ["openNode", "openShellFileImmediately", "openWorkspaceTab"]) {
      expect(body(name), name).toContain("applyDocumentOpenLayout();");
    }
    // Project docs cards, the tree, search results, links, Quick open, Ctrl+K, recent and
    // pinned items all call openNode, openNodeInTree or openDocumentHit, which call openNode.
    expect(body("openNodeInTree")).toContain("await openNode(nodeId, options)");
    expect(body("openDocumentHit")).toContain("await openNode(nodeId, { projectId, allowProjectSwitch: true })");
    expect(app).toMatch(/projectSidebarCollapsedForLayout\(\s*primaryView,\s*projectView,\s*paneCollapsed\.left,\s*projectSidebarFocus,\s*compactProjectWindow,\s*startupPreferences\.documentSidebar\s*\)/);
    expect(app).toMatch(/projectInspectorCollapsedForLayout\([\s\S]{0,200}detailsClosedForDocument\s*\)/);
    expect(app).toContain("projectInspectorAutoCollapses(projectView, inspectorLayoutCompact)");
  });

  it("the status bar says the sidebar was hidden, and how to show it, only when the open hid it", () => {
    // A showing sidebar that the open hides: the default choice, or a narrow window.
    expect(documentOpenHidesSidebar(false, false, false, true, false, "hide")).toBe(true);
    expect(documentOpenHidesSidebar(false, false, false, true, true, "keep")).toBe(true);
    // Nothing to say: already hidden, "Leave it as it is", a tour keeping it, or a sidebar the person brought back.
    expect(documentOpenHidesSidebar(true, false, false, true, false, "hide")).toBe(false);
    expect(documentOpenHidesSidebar(false, false, false, true, false, "keep")).toBe(false);
    expect(documentOpenHidesSidebar(false, true, false, true, false, "hide")).toBe(false);
    expect(documentOpenHidesSidebar(false, false, false, false, false, "hide")).toBe(false);
    // It agrees with the layout rule for every combination.
    for (const a of BOOLS) for (const b of BOOLS) for (const c of BOOLS) for (const choice of ["hide", "keep"] as const) {
      expect(documentOpenHidesSidebar(false, false, a, b, c, choice)).toBe(projectSidebarCollapsedForLayout("project", "files", a, b, c, choice));
    }
    expect(SIDEBAR_HIDDEN_FOR_DOCUMENT_NOTE).toBe("The sidebar is hidden to make room. The arrow on the left edge shows it again.");
    // The sentence leads, so a status bar that cuts the end never cuts the way back.
    expect(statusWithSidebarNote("Opened README.md", true)).toBe(`${SIDEBAR_HIDDEN_FOR_DOCUMENT_NOTE} Opened README.md.`);
    expect(statusWithSidebarNote("Opened notes.md.", true)).toBe(`${SIDEBAR_HIDDEN_FOR_DOCUMENT_NOTE} Opened notes.md.`);
    expect(statusWithSidebarNote("Opened README.md", false)).toBe("Opened README.md");
    // The arrow it names is the sidebar's own button.
    expect(app).toContain('aria-label={leftPaneCollapsedForLayout ? "Show the sidebar" : "Hide the sidebar"}');
    // Each open path reads the answer before it changes the view and says it with "Opened".
    const body = (name: string) => {
      const head = `const ${name} = useCallback`;
      const start = app.indexOf(head);
      return app.slice(start, app.indexOf("useCallback", start + head.length));
    };
    for (const name of ["openNode", "openShellFileImmediately", "openWorkspaceTab"]) {
      const text = body(name);
      const readAt = text.indexOf("documentOpenHidesSidebarRef.current");
      expect(readAt, name).toBeGreaterThan(-1);
      expect(readAt, name).toBeLessThan(text.indexOf('setProjectView("files")'));
      expect(text, name).toMatch(/setStatusText\(statusWithSidebarNote\([\s\S]{0,400}sidebarHiddenByOpen\s*\)\);/);
    }
    // A refresh of the open document changes no view, so it says nothing.
    expect(body("openNode")).toContain("const sidebarHiddenByOpen = !refreshOnly && documentOpenHidesSidebarRef.current;");
    // "Opened it and showed where it is in Files." replaces "Opened …" right after, so it carries the sentence once.
    expect(body("openNode")).toContain("if (!refreshOnly) sidebarHiddenByOpenNodeRef.current = sidebarHiddenByOpen ? nodeId : null;");
    expect(body("revealNodeInLoadedTree")).toContain('statusWithSidebarNote("Opened it and showed where it is in Files.", takeSidebarHiddenByOpen(nodeId))');
    expect(app).toMatch(/if \(!leftPaneCollapsedForLayout\) sidebarHiddenByOpenNodeRef\.current = null;/);
  });
});

// ---------------------------------------------------------------------------------------
// Fix round after 22v
// ---------------------------------------------------------------------------------------

describe("22v M1. a saved review never reads as an all-clear", () => {
  it("keeps its card at the top and says it was saved, not read again", () => {
    expect(recapCoverageAtTop("full", true)).toBe(true);
    const html = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: changeSet("full"), savedReview: true }));
    const at = positions(html);
    expect(at.sourcesCard).toBeLessThan(at.chips);
    expect(at.chips).toBeLessThan(at.files);
    expect(html).not.toContain("All sources read<");
    expect(html).toContain(SAVED_REVIEW_COVERAGE.title);
    expect(html).toContain("not checked again now");
    expect(html).toContain("When it was saved:");
    // Keyed on the saved entry really being selected: a key whose entry dropped off the
    // list loads a fresh combined read, which must not be labelled "saved".
    expect(read("../views/RecapView.tsx")).toContain("savedReview={Boolean(selectedLedger)}");
  });

  it("a review saved while something couldn't be read says so on the card itself (22v2 L2)", () => {
    const partial = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: changeSet("partial"), savedReview: true }));
    const visible = partial.slice(0, partial.indexOf("<details"));
    expect(SAVED_REVIEW_INCOMPLETE).toBe(" Some sources couldn’t be read when it was saved.");
    expect(visible).toContain(`${SAVED_REVIEW_COVERAGE.note}${SAVED_REVIEW_INCOMPLETE}`);
    const full = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: changeSet("full"), savedReview: true }));
    expect(full).not.toContain("when it was saved.");
    // A view read now keeps its own warning and never gets the saved sentence.
    expect(renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: changeSet("partial") }))).not.toContain("when it was saved.");
  });

  it("choosing Leave it as it is gives back a Details panel that Close it had closed (22v2 L3)", () => {
    expect(app).toMatch(/useEffect\(\(\) => \{\s*if \(startupPreferences\.documentDetails === "keep"\) setDetailsClosedForDocument\(false\);\s*\}, \[startupPreferences\.documentDetails\]\);/);
  });
});

describe("22v M2. the already-there count is literally true", () => {
  it("says 'already broken' only when every row is a missing target", () => {
    expect(alreadyBrokenCountLabel([row("unresolved_markdown_link")])).toBe("1 link already broken");
    expect(alreadyBrokenCountLabel([row("unresolved_markdown_link"), row("missing_model_reference")])).toBe("2 links already broken");
    expect(alreadyBrokenCountLabel([row("workflow_unparsed")])).toBe("1 link problem already there");
    expect(alreadyBrokenCountLabel([row("unresolved_markdown_link"), row("ambiguous_markdown_link")])).toBe("2 link problems already there");
    expect(alreadyBrokenTitle([row("unresolved_markdown_link")])).toBe("Links already broken");
    expect(alreadyBrokenTitle([row("ambiguous_model_reference")])).toBe("Link problems already there");
    const review = read("../views/ReviewImpactView.tsx");
    expect(review).toContain("alreadyBrokenCountLabel(alreadyBroken)");
    expect(review).toContain("<span>{alreadyBrokenTitle(alreadyBroken)}</span>");
    expect(review).not.toContain('<span>Links already broken</span>');
  });
});

describe("22v item 5. a change from Git says it came from Git", () => {
  it("words the source and how it was read for where the change came from", () => {
    // The real shape: session_changes.rs's patch arm writes source "Git working tree diff",
    // confidence "observed", provenance "Recorded session patch".
    expect(editOrigin("Git working tree diff")).toBe("git");
    expect(friendlyEditSource("Git working tree diff")).toBe("From Git: changes not in a commit yet");
    expect(friendlyEditSource("Git staged diff")).toBe("From Git: changes ready for the next commit");
    expect(friendlyEditSource("Git commits since last review")).toBe("From Git: commits since your last review");
    expect(friendlyEditSource("Git status")).toBe("From Git");
    expect(friendlyConfidence("observed", "Git working tree diff")).toBe("Read from Git on this PC");
    expect(friendlyConfidence("observed", "Codex · rollout")).toBe("Read straight from what your AI tool saved");
    expect(friendlyConfidence("observed", "Code Hangar verified write")).toBe("Read from Code Hangar's own record of the edit");
    // "All changes together" puts the source's name in front of each edit's own source
    // (project_review.rs: format!("{} · {}", source.source_kind, edit.source)).
    expect(editOrigin("Local Git · Git working tree diff")).toBe("git");
    expect(friendlyEditSource("Local Git · Git working tree diff")).toBe("From Git: changes not in a commit yet");
    expect(friendlyConfidence("observed", "Local Git · Git working tree diff")).toBe("Read from Git on this PC");
    expect(friendlyEditSource("Saved edits · Code Hangar verified write")).toBe("Saved in Code Hangar");
    expect(friendlyConfidence("observed", "Saved edits · Code Hangar verified write")).toBe("Read from Code Hangar's own record of the edit");
    expect(editOrigin("ChatGPT · Codex · rollout")).toBe("conversation");
    expect(friendlyConfidence("observed", "ChatGPT · Codex · rollout")).toBe("Read straight from what your AI tool saved");
    // A conversation whose name merely starts with "Git" is still a conversation.
    expect(editOrigin("Git cleanup chat · Claude Code")).toBe("conversation");
    const git = {
      ...changeSet("full"),
      files: [{ path: "README.md", addedLines: 1, removedLines: 0, edits: [{
        source: "Git working tree diff", summary: "Recorded file patch", provenance: "Recorded session patch", confidence: "observed",
        reality: null, request: null, addedLines: 1, removedLines: 0,
        hunks: [{ header: "@@ -1 +1 @@", oldStart: 1, newStart: 1, lines: [{ kind: "added", content: "x", oldLine: null, newLine: 1 }] }]
      }] }]
    } as unknown as SessionChangeSet;
    const html = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: git }));
    expect(html).toContain("From Git: changes not in a commit yet");
    expect(html).toContain("Read from Git on this PC");
    expect(html).not.toContain("Read straight from what your AI tool saved");
    expect(html).not.toContain("Recorded by Git working tree diff");
    // The technical source line still shows the raw source.
    expect(html).toContain("<code>Git working tree diff</code>");
  });
});

// Live walk of 28 Nov 2026: clicking the Files tab hides the sidebar as opening a
// document does, and said nothing.
describe("the Files tab says the sidebar was hidden too", () => {
  const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

  it("asks with the project focus on, because the tab turns it on before hiding", () => {
    expect(app).toMatch(/const filesTabHidesSidebarNow = documentOpenHidesSidebar\(\s*leftPaneCollapsedForLayout,\s*tourActive,\s*paneCollapsed\.left,\s*true,\s*compactProjectWindow,\s*startupPreferences\.documentSidebar\s*\);/);
    // A sidebar the person brought back (focus off) still hides on the Files tab.
    expect(documentOpenHidesSidebar(false, false, false, true, false, "hide")).toBe(true);
    expect(documentOpenHidesSidebar(false, false, false, true, false, "keep")).toBe(false);
    expect(documentOpenHidesSidebar(true, false, false, true, false, "hide")).toBe(false);
  });

  it("only the Files tab adds the sentence to its status", () => {
    const start = app.indexOf("const showProjectWorkspace = useCallback");
    const body = app.slice(start, app.indexOf("useCallback", start + 40));
    expect(body).toMatch(/setStatusText\(statusWithSidebarNote\(\s*workspaceRouteStatusText\(\{ primaryView: "project", projectView: view \}\),\s*view === "files" && filesTabHidesSidebarRef\.current\s*\)\);/);
    expect(statusWithSidebarNote("Project opened: Files.", true)).toBe(`${SIDEBAR_HIDDEN_FOR_DOCUMENT_NOTE} Project opened: Files.`);
  });
});

describe("the Files tab reads a value that is kept current", () => {
  it("stores the answer after every render that changes it", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toMatch(/useEffect\(\(\) => \{\s*filesTabHidesSidebarRef\.current = filesTabHidesSidebarNow;\s*\}, \[filesTabHidesSidebarNow\]\);/);
    expect(app).toMatch(/useEffect\(\(\) => \{\s*documentOpenHidesSidebarRef\.current = documentOpenHidesSidebarNow;\s*\}, \[documentOpenHidesSidebarNow\]\);/);
  });
});
