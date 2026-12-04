import { describe, expect, it, vi } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { EXAMPLE_CONVERSATIONS, exampleProjectRecap, fixtureApi } from "../fixtures";
import { GuidedTour } from "../views/GuidedTourSpotlight";
import { guidedTourStepCopy, TOUR_FINISH_LABELS } from "../views/GuidedTour";
import { connectorGuidedTourStepCopy } from "../views/ConnectorGuidedTour";
import { onlyExampleProjects, onlyExampleProjectsText } from "../projectVisibility";
import { OrganizeView } from "../views/OrganizeView";
import { projectAppMetas, displayAppText } from "../app-meta";
import { ProjectConnectionsHome, sessionCardHelp } from "../views/ProjectHomeViews";
import { discoverSessionHelp } from "../views/DiscoverView";
import { RecapChangeSet } from "../views/RecapView";
import { EXAMPLE_PROJECT_LOCATION, dependentSentence, displayLocalPath, isAlreadyBrokenLink } from "../ui";
import { cleanupNextStep, safeManageAttentionCounts } from "../views/ReviewImpactView";
import { ContextMenu, contextMenuItemHelp } from "../ContextMenu";
import { CHECK_IN_USE_OFF_REASON, INSPECTOR_NO_FILE_REASON, inspectorActionHelp, notInListReason } from "../disabledReasons";
import { CommentsPanel } from "../views/CommentsPanel";
import { BEGINNER_HELP } from "../BeginnerHelp";
import { COMMANDS_BUTTON_HELP, DETAILED_VIEW_SWITCH_LABEL, detailedViewSwitchHelp } from "../topbarControls";
import { GUIDE_KEEP_CLEAR_ATTRIBUTE, GUIDE_TARGET_ATTRIBUTE, guideAvoidRect } from "../guideCoachPlacement";
import type { GraphMap, ProjectSummary } from "../types";

// Fixes from two first-time users' reports (first-use review, 27 Nov 2026):
// .local/PRIMEIROS-5-MINUTOS-2026-11-27.md. Each block fails without its fix.

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
const app = read("../App.tsx");

describe("1. finishing the welcome tour never hides the example projects", () => {
  it("offers Add projects… and a plain Finish on the last step of an empty first run, in both editions", () => {
    for (const copy of [guidedTourStepCopy, connectorGuidedTourStepCopy]) {
      const outro = copy("first-run", false).at(-1)!;
      expect(outro.actionLabel).toBe(TOUR_FINISH_LABELS.addProjects);
      expect(outro.secondaryActionLabel).toBe("Finish");
      expect(`${outro.body} ${outro.actionHelp} ${outro.secondaryActionHelp}`).not.toMatch(/hidden|hides|saved choice/);
      // A run with projects of its own, and a replay, keep their single button.
      expect(copy("first-run", true).at(-1)!.secondaryActionLabel).toBeUndefined();
      expect(copy("replay", false).at(-1)!.secondaryActionLabel).toBeUndefined();
    }
  });

  it("renders both buttons on the last card and tells Finish apart from Add projects…", () => {
    const outro = guidedTourStepCopy("first-run", false).at(-1)!;
    const onFinish = vi.fn();
    const html = renderToStaticMarkup(createElement(GuidedTour, { steps: [outro], mode: "first-run", productName: "Code Hangar", onFinish, onSkip: vi.fn() }));
    expect(html).toContain(">Finish</button>");
    expect(html).toContain(">Add projects…</button>");
    const spotlight = read("../views/GuidedTourSpotlight.tsx");
    expect(spotlight).toContain('onClick={() => onFinish("secondary")}');
    expect(spotlight).toContain('if (isLast) onFinish("primary");');
  });

  it("wires finishTour so neither button hides the examples or claims a saved choice", () => {
    const finish = app.slice(app.indexOf("const finishTour = useCallback"), app.indexOf("const skipTour = useCallback"));
    expect(finish).not.toContain("setShowDemoProjects(");
    expect(finish).toContain('if (choice === "primary") setAddProjectsVisible(true);');
    const overview = read("../views/OverviewView.tsx");
    expect(overview).not.toContain("Using your saved choice for example projects.");
  });
});

describe("2. only example projects is not 'no projects yet'", () => {
  const example = (id: number): ProjectSummary => ({ id, name: `Example ${id}`, path: `fixture://set-${id}`, source: "fixture", contextCount: 1, pinned: false, protectedLevel: null, scanState: "scanned", scanRootId: null });
  const own: ProjectSummary = { ...example(9), source: "scan", path: "C:\\Work\\app" };

  it("says so plainly in one sentence, the same on every sibling", () => {
    expect(onlyExampleProjectsText("get started")).toBe("Only the example projects so far. Add your own to get started.");
    expect(onlyExampleProjects([example(1), example(2)])).toBe(true);
    expect(onlyExampleProjects([example(1), own])).toBe(false);
    expect(onlyExampleProjects([])).toBe(false);
    // Only while the examples are shown (design round, 27 Nov 2026: L4).
    expect(app).toMatch(/onlyExampleProjects\(loadedProjects\)[\s\S]{0,240}shouldShowDemoProjects\(loadedProjects, showDemoProjectsRef\.current\)\s*\? onlyExampleProjectsText\("get started"\)/);
    expect(app).toContain("The example projects are hidden, and none of your own are added yet.");
  });

  it("Storage overview › Projects by location names the example projects", () => {
    const render = (projects: ProjectSummary[]) => renderToStaticMarkup(createElement(OrganizeView, { active: true, projects, onOpenNode: vi.fn(), onSafeManageProject: vi.fn() }));
    const examplesOnly = render([example(1), example(2), example(3)]);
    expect(examplesOnly).toContain("Only the example projects so far. Add your own to see where they are on disk.");
    expect(examplesOnly).not.toContain("No projects added yet");
    expect(render([])).toContain("No projects added yet.");
  });
});

describe("3. the example projects agree with themselves", () => {
  const exampleTotal = async (projectId: number) => {
    const tree = await fixtureApi.projectNavTree(projectId);
    return tree.reduce((sum, item) => sum + (item.aggregatePhysicalBytes ?? 0), 0);
  };

  it("File links shows the example's own small files, never gigabyte models or hundreds of cache items", async () => {
    for (const project of await fixtureApi.projectsList()) {
      const total = await exampleTotal(project.id);
      const map = await fixtureApi.projectGraphMap(project.id, 300);
      expect(map.totalNodes).toBeLessThan(10);
      for (const node of map.nodes) expect(node.physicalBytes ?? 0).toBeLessThanOrEqual(total);
      for (const issue of map.issues) expect(issue.projectId).toBe(project.id);
    }
    const docs = await fixtureApi.projectGraphMap(1, 300);
    expect(docs.issues.map((issue) => `${issue.sourcePath} -> ${issue.target}`)).toEqual(["README.md -> missing-note.md"]);
  });

  it("badges name exactly the apps of the project's example conversations", async () => {
    const projects = await fixtureApi.projectsList();
    const report = await fixtureApi.projectDiscoveryReport();
    for (const project of projects) {
      const linked = report.sessions.filter((session) => session.linkedRegisteredProjectIds.includes(project.id));
      expect(projectAppMetas(project).filter((meta) => meta.label !== "Other").map((meta) => meta.label).sort()).toEqual(linked.map((session) => displayAppText(session.sessionKind)).sort());
    }
  });

  it("every recorded change is to a file of that project, in the words the file holds now", async () => {
    const files = new Map<number, Map<string, string>>();
    for (const project of await fixtureApi.projectsList()) {
      const docs = await fixtureApi.projectContextFiles(project.id);
      const bodies = new Map<string, string>();
      for (const doc of docs) {
        const preview = await fixtureApi.filePreview(doc.nodeId, "source", false, undefined, project.id);
        if (preview.source != null) bodies.set(doc.path, preview.source);
      }
      files.set(project.id, bodies);
    }
    const changes = [
      ...EXAMPLE_CONVERSATIONS.map((conversation) => ({ projectId: conversation.projectId, set: conversation.changeSet() })),
      { projectId: 3, set: await fixtureApi.projectGitChangeSet(3) }
    ];
    const seen = new Map<string, number>();
    for (const { projectId, set } of changes) {
      for (const file of set.files) {
        const body = files.get(projectId)?.get(file.path);
        expect(body, `${file.path} in project ${projectId}`).toBeDefined();
        const lines = body!.split("\n");
        for (const line of file.edits.flatMap((edit) => edit.hunks.flatMap((hunk) => hunk.lines))) {
          if (line.kind === "added" || line.kind === "context") expect(lines[(line.newLine ?? 0) - 1]).toBe(line.content);
          if (line.kind === "removed") expect(lines).not.toContain(line.content);
        }
        // The same change never shows up in two projects.
        const key = file.edits.flatMap((edit) => edit.hunks.flatMap((hunk) => hunk.lines.map((line) => line.content))).join("\n");
        expect(seen.has(key) && seen.get(key) !== projectId).toBe(false);
        seen.set(key, projectId);
      }
    }
  });

  it("only the Git example has Git changes, and a Git change has no 'You asked'", async () => {
    for (const project of await fixtureApi.projectsList()) {
      const git = await fixtureApi.projectGitStatus(project.id);
      const changes = await fixtureApi.projectGitChangeSet(project.id);
      expect(changes.files.length > 0).toBe(git.hasGit);
      for (const edit of changes.files.flatMap((file) => file.edits)) expect(edit.request ?? null).toBeNull();
    }
    // Before any conversation is found, What changed for the docs example is empty,
    // as Overview's "No new AI work since you last reviewed" says.
    expect(exampleProjectRecap(1, []).files).toEqual([]);
    expect(exampleProjectRecap(3, []).files.map((file) => file.path)).toEqual(["README.md"]);
  });

  it("a hidden file shows the same size in Details as in the file tree", async () => {
    const tree = await fixtureApi.projectNavTree(2);
    const env = tree.find((item) => item.displayName === ".env")!;
    const preview = await fixtureApi.filePreview(env.nodeId!, "rendered", false, undefined, 2);
    expect(preview.state).toBe("blocked");
    expect(preview.sizeBytes).toBe(env.aggregateApparentBytes);
  });
});

describe("4. no internal example names on screen", () => {
  // Keys that carry internal ids or addresses; addresses are checked through displayLocalPath.
  const ID_KEYS = new Set(["planId", "previewId", "jobId", "groupId", "targetFingerprint", "source", "app", "apps", "sourceKind", "kind", "graphKind", "itemKind", "classification", "status", "level", "confidence", "tier", "risk", "schema"]);
  const PATH_KEYS = new Set(["path", "sourcePath", "linkedProjectPaths", "displayPath", "targetPath", "missingPath"]);
  const visibleStrings = (value: unknown, key = ""): string[] => {
    if (typeof value === "string") {
      if (ID_KEYS.has(key)) return [];
      return [PATH_KEYS.has(key) ? displayLocalPath(value) : value];
    }
    if (Array.isArray(value)) return value.flatMap((item) => visibleStrings(item, key));
    if (value && typeof value === "object") return Object.entries(value).flatMap(([childKey, child]) => visibleStrings(child, childKey));
    return [];
  };

  it("no text the examples put on screen says fixture", async () => {
    const projects = await fixtureApi.projectsList();
    const report = await fixtureApi.projectDiscoveryReport();
    const outputs: unknown[] = [projects, report.sessions];
    for (const project of projects) {
      const tree = await fixtureApi.projectNavTree(project.id);
      outputs.push(tree, await fixtureApi.projectContextFiles(project.id), await fixtureApi.projectGraphMap(project.id, 300));
      outputs.push(await fixtureApi.projectGitChangeSet(project.id), await fixtureApi.watcherStatus(project.id, tree[0]?.nodeId ?? null));
      const plan = await fixtureApi.operationPlanBuild(project.id, "Back up and move");
      outputs.push(plan.items, plan.danglingAfter, await fixtureApi.riskReportBuild(plan));
      for (const item of tree.flatMap(function walk(node): typeof tree { return [node, ...node.children.flatMap(walk)]; })) {
        if (item.nodeId) outputs.push(await fixtureApi.filePreview(item.nodeId, "rendered", false, undefined, project.id));
        outputs.push(await fixtureApi.folderExplanation(item.id));
      }
    }
    for (const session of report.sessions) {
      outputs.push(await fixtureApi.sessionChangeSet(session.path), await fixtureApi.sessionPreview(session.path));
      outputs.push(sessionCardHelp(session), discoverSessionHelp(session));
    }
    const offenders = outputs.flatMap((output) => visibleStrings(output)).filter((text) => /fixture/i.test(text));
    expect(offenders.join(" | ")).toBe("");
  });

  it("conversations are titled by what was asked, not by their file name", async () => {
    const report = await fixtureApi.projectDiscoveryReport();
    const titles = report.sessions.map((session) => session.displayName);
    expect(titles).toContain("Link the README to the other pages");
    for (const title of titles) expect(title).not.toMatch(/\.(jsonl?|db)$|fixture/i);
  });

  it("an example project's address never reaches the screen, in either app", async () => {
    expect(displayLocalPath("fixture://markdown-project")).toBe(EXAMPLE_PROJECT_LOCATION);
    expect(displayLocalPath("fixture://markdown-project/docs/overview.md")).toBe("docs/overview.md");
    expect(displayLocalPath("C:/Work/app")).toBe("C:\\Work\\app");
    // The desktop graph map gives the project node its fixture:// path, so File links
    // shows rows through displayLocalPath.
    const homeViews = read("../views/ProjectHomeViews.tsx");
    expect(homeViews).not.toMatch(/<small>\{(node|relationship)\.path\}<\/small>/);
    for (const project of await fixtureApi.projectsList()) {
      const graphMap: GraphMap = await fixtureApi.projectGraphMap(project.id, 300);
      const html = renderToStaticMarkup(createElement(ProjectConnectionsHome, {
        preview: null, relationships: null, relationshipsMembership: null, relationshipsLoading: false,
        graphMap, graphMapLoading: false, graphMapError: null,
        graphMapExpansion: { status: "idle", loadedItems: graphMap.nodes.length, totalItems: graphMap.totalNodes, message: null },
        onExpandGraphMap: vi.fn(), onPauseGraphMap: vi.fn(), onContinueGraphMap: vi.fn(), onOpen: vi.fn(), onContextMenu: vi.fn()
      }));
      expect(html).not.toMatch(/fixture/i);
      expect(html).not.toContain("so far");
      expect(html).not.toContain("to check in caches");
    }
    for (const conversation of EXAMPLE_CONVERSATIONS) {
      const html = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: { path: conversation.path, ...conversation.changeSet() } }));
      expect(html).not.toMatch(/fixture/i);
    }
  });
});

describe("5. a link already broken is not 'would break'", () => {
  it("the docs example's missing-note link is called broken already, and the next step doesn't point at it", async () => {
    const plan = await fixtureApi.operationPlanBuild(1, "Back up and move");
    const counts = safeManageAttentionCounts(plan, 0);
    expect(counts.dependents).toBe(0);
    expect(counts.brokenLinks).toBe(1);
    expect(dependentSentence(plan.danglingAfter[0])).toBe("README.md links to missing-note.md, which isn't there now.");
    const next = cleanupNextStep({ linksComplete: true, partial: false, counts, backupReady: false, mutationAvailable: true });
    expect(`${next.title} ${next.detail}`).not.toContain("would break");
  });

  it("a link from another file into the check would break, and the step names both files", async () => {
    const overviewId = (await fixtureApi.projectContextFiles(1)).find((file) => file.path === "docs/overview.md")!.nodeId;
    const plan = await fixtureApi.operationPlanBuild(overviewId, "Back up and move");
    const wouldBreak = plan.danglingAfter.filter((item) => !isAlreadyBrokenLink(item));
    // README.md and prompts/system.md (a reference-style link) both link to it.
    expect(wouldBreak.map(dependentSentence)).toEqual([
      "Removing docs/overview.md would break the link in README.md.",
      "Removing docs/overview.md would break the link in prompts/system.md."
    ]);
    const counts = safeManageAttentionCounts(plan, 0);
    expect(counts).toMatchObject({ dependents: 2, brokenLinks: 0 });
    const several = cleanupNextStep({ linksComplete: true, partial: false, counts, firstDependent: wouldBreak[0], backupReady: false, mutationAvailable: true });
    expect(several.title).toBe("Next: look at the 2 links that would break");
    const one = cleanupNextStep({ linksComplete: true, partial: false, counts: { ...counts, dependents: 1 }, firstDependent: wouldBreak[0], backupReady: false, mutationAvailable: true });
    expect(one.title).toBe("Next: look at the link that would break");
    expect(one.detail).toBe("Removing docs/overview.md would break the link in README.md. Deleting or moving it would leave that link pointing nowhere.");
  });

  it("matches what the desktop plan sends: local rows carry the link-check kind, forward rows markdown_link or workflow", () => {
    expect(isAlreadyBrokenLink({ crossProject: false, dependencyKind: "unresolved_markdown_link" })).toBe(true);
    expect(isAlreadyBrokenLink({ crossProject: false, dependencyKind: "markdown_link" })).toBe(false);
    expect(isAlreadyBrokenLink({ crossProject: false, dependencyKind: "workflow" })).toBe(false);
    expect(isAlreadyBrokenLink({ crossProject: true, dependencyKind: "missing_model_reference" })).toBe(false);
    const review = read("../views/ReviewImpactView.tsx");
    expect(review).not.toContain("An estimate, not the size of the move");
    expect(review).not.toContain("They link to something here, so deleting or moving it would leave them with a broken link.");
    // The title is "Links already broken" only when every row is a missing target (22v).
    expect(review).toContain("title={alreadyBrokenTitle(alreadyBroken)}");
  });
});

describe("6. the view switch reads one way", () => {
  it("is one switch labelled Detailed view whose checked state is the look", () => {
    expect(DETAILED_VIEW_SWITCH_LABEL).toBe("Detailed view");
    expect(app).toContain('role="switch"');
    expect(app).toContain("aria-label={DETAILED_VIEW_SWITCH_LABEL}");
    expect(app).toContain("aria-checked={advancedMode}");
    expect(app).toContain('<span className="tb-label">{DETAILED_VIEW_SWITCH_LABEL}</span>');
    expect(app).toContain('<span className={`tb-switch ${advancedMode ? "on" : ""}`} aria-hidden="true" />');
    expect(app).not.toContain('{advancedMode ? "Detailed" : "Simple"}');
    expect(detailedViewSwitchHelp(false)).toMatch(/^Detailed view is off/);
    expect(detailedViewSwitchHelp(true)).toMatch(/^Detailed view is on/);
  });
});

describe("7. a disabled item says why it is off", () => {
  it("a context menu item shows its reason while disabled", () => {
    const item = { id: "x", label: "Review & clean", help: "Run a cleanup check.", disabled: true, disabledReason: notInListReason("docs"), onSelect: vi.fn() };
    expect(contextMenuItemHelp(item, "docs")).toBe("Off for docs: Code Hangar's list has no entry of its own for it.");
    expect(contextMenuItemHelp({ ...item, disabled: false }, "docs")).toBe("Run a cleanup check.");
    const html = renderToStaticMarkup(createElement(ContextMenu, { menu: { x: 0, y: 0, label: "docs", items: [item] }, onClose: vi.fn() }));
    expect(html).toContain(`data-help="Off for docs: Code Hangar&#x27;s list has no entry of its own for it."`);
    // Keyboard and screen-reader users reach it too (design round, 27 Nov 2026): the item
    // stays focusable, says it is unavailable, and its description is the reason.
    expect(html).toContain('aria-disabled="true"');
    expect(html).not.toMatch(/<button[^>]*\sdisabled=""/);
    const describedBy = /aria-describedby="([^"]+)"/.exec(html)?.[1];
    expect(describedBy).toBeTruthy();
    expect(html).toContain(`id="${describedBy}" hidden="" style="display:none">Off for docs: Code Hangar&#x27;s list has no entry of its own for it.</span>`);
  });

  it("every disabled item in the app's own menus carries a reason", () => {
    // Each menu item object runs from its `id:` to its `onSelect`; one with `disabled:`
    // must also carry `disabledReason:` (command palette entries use `run:` instead).
    let checked = 0;
    for (const source of [app, read("../views/RecoveryView.tsx")]) {
      for (const match of source.matchAll(/\bdisabled: /g)) {
        const at = match.index ?? 0;
        const start = source.lastIndexOf("id: \"", at);
        const end = source.indexOf("onSelect", at);
        if (start < 0 || end < 0) continue;
        const item = source.slice(start, end);
        if (!/\blabel:/.test(item) || /\brun:|\bhint:/.test(item) || item.includes("onSelect")) continue;
        checked += 1;
        expect(item, item.slice(0, 160)).toMatch(/disabledReason:/);
      }
    }
    // Tree menu (6), project menu (3), tab menu (4), Recovery restore (2).
    expect(checked).toBeGreaterThanOrEqual(15);
  });

  it("the Details panel's checks say why they are off", () => {
    expect(inspectorActionHelp("See whether another program has this file open.", CHECK_IN_USE_OFF_REASON)).toBe(CHECK_IN_USE_OFF_REASON);
    expect(inspectorActionHelp("Look for duplicates.", null)).toBe("Look for duplicates.");
    expect(INSPECTOR_NO_FILE_REASON).toBe("Off until a file is open here.");
    const inspector = read("../views/InspectorView.tsx");
    expect(inspector).toContain("checkInUseOffReason(mutationAvailable, mutationCapabilityCheck)");
    expect(inspector.match(/help=\{\(offReason\) => inspectorActionHelp\(/g)).toHaveLength(4);
    // Every Explore this file button goes through the focusable, described button.
    expect(inspector).not.toMatch(/<button type="button" disabled=\{!preview/);
  });
});

describe("8. two comment areas, two names", () => {
  it("the project page's comments are Project comments, accessible names included", () => {
    const html = renderToStaticMarkup(createElement(CommentsPanel, { nodeId: 1, scope: "project", showHelp: true }));
    expect(html).toContain('aria-label="Project comments"');
    expect(html).toContain("Project comments");
    expect(html).toContain('aria-label="Add a project comment"');
    expect(html).not.toContain("File comments");
    expect(BEGINNER_HELP.projectComments.title).toBe("Project comments");
    expect(read("../views/ProjectHomeViews.tsx")).toContain('showHelp scope="project" />');
    const file = renderToStaticMarkup(createElement(CommentsPanel, { nodeId: 1 }));
    expect(file).not.toContain("Project comments");
  });
});

describe("9. small ones", () => {
  it("the hidden-contents heading is readable on the dark theme, scoped to the app shell", () => {
    const css = read("../styles.css");
    const rule = css.match(/\.app-shell\[data-theme="oled"\] \.blocked-preview h2 \{([^}]+)\}/);
    expect(rule?.[1]).toContain("color: #ffd2a1");
  });

  it("the keyboard icon says it opens the command list", () => {
    expect(COMMANDS_BUTTON_HELP).toMatch(/^Opens the command list \(Ctrl\+K\)/);
    expect(app).toContain('data-help={viewerActive ? "Exit Viewer first to use commands." : COMMANDS_BUTTON_HELP}');
  });

  it("the guide card keeps clear of Text size while it explains it", () => {
    const settings = read("../views/SettingsView.tsx");
    expect(settings).toContain(`<div className="dashboard-card" ${GUIDE_KEEP_CLEAR_ATTRIBUTE}="" data-help="Changes how big text and spacing are everywhere in Code Hangar.`);
    const rect = (left: number, top: number, width: number, height: number) => ({ left, top, right: left + width, bottom: top + height, width, height, x: left, y: top, toJSON: () => ({}) });
    const element = (attribute: string, box: ReturnType<typeof rect>) => ({ attribute, getBoundingClientRect: () => box, querySelector: () => null });
    const keepClear = element(GUIDE_KEEP_CLEAR_ATTRIBUTE, rect(300, 100, 600, 160));
    const doc = (marked: unknown[], keep: unknown[]) => ({
      querySelector: (selector: string) => selector.includes(GUIDE_TARGET_ATTRIBUTE) ? marked[0] ?? null : null,
      querySelectorAll: (selector: string) => selector.includes(GUIDE_KEEP_CLEAR_ATTRIBUTE) ? keep : []
    }) as unknown as Document;
    expect(guideAvoidRect(doc([], [keepClear]))).toEqual({ left: 300, top: 100, right: 900, bottom: 260 });
    expect(guideAvoidRect(doc([], []))).toBeNull();
    expect(read("../views/LearningCenter.tsx")).toContain("guideAvoidRect(surface.ownerDocument)");
  });
});
