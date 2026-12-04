// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { BEGINNER_HELP, conceptHelpEntry, FILE_ACTIONS_OFF_HELP_ENTRIES } from "../BeginnerHelp";

const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
const contextMenuSource = readFileSync(new URL("../ContextMenu.tsx", import.meta.url), "utf8");
const projectHomeSource = readFileSync(new URL("../views/ProjectHomeViews.tsx", import.meta.url), "utf8");
const recapSource = readFileSync(new URL("../views/RecapView.tsx", import.meta.url), "utf8");
const settingsSource = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8");
const stylesSource = readFileSync(new URL("../styles.css", import.meta.url), "utf8");

describe("beginner help catalogue", () => {
  it("gives every supported concept a short two-part explanation", () => {
    expect(Object.keys(BEGINNER_HELP).length).toBeGreaterThanOrEqual(20);
    for (const entry of Object.values(BEGINNER_HELP)) {
      expect(entry.title.trim().length).toBeGreaterThan(0);
      expect(entry.paragraphs).toHaveLength(2);
      expect(entry.paragraphs.every((paragraph) => paragraph.trim().length >= 40)).toBe(true);
    }
  });

  it("defines Git and its risky verbs without implying Code Hangar can run them", () => {
    const gitHelp = BEGINNER_HELP.git.paragraphs.join(" ");
    expect(gitHelp).toContain("A commit is a named snapshot");
    expect(gitHelp).toContain("A branch is a separate line of work");
    expect(gitHelp).toContain("does not commit, push or change branches");
  });

  it("defines forgotten projects and protected files the way the code behaves", () => {
    const forgotten = BEGINNER_HELP.forgotten.paragraphs.join(" ");
    // hangar-db only scores projects already added; nothing moved or vanished is implied.
    expect(forgotten).toContain("one you've added that looks left alone");
    expect(forgotten).toContain("not advice to delete");
    expect(forgotten).not.toMatch(/no longer registered|active root|moved or vanished/i);
    expect(BEGINNER_HELP.unreferenced.paragraphs.join(" ")).not.toMatch(/forgotten/i);

    const protectedHelp = BEGINNER_HELP.protected.paragraphs.join(" ");
    // Backup and move include private and protected files after a warning (App.tsx backup disclosure).
    expect(protectedHelp).toContain("If you back up and move, they're included, and you're warned first");
    expect(protectedHelp).toContain("aren't counted in the space estimate");
    expect(protectedHelp).toContain("Show contents never turns on editing or sending to AI");
    expect(protectedHelp).not.toMatch(/refuses to (inspect|modify)|never touched|untouched/i);
  });

  it("uses the glossary words, never the retired ones", () => {
    const text = Object.values(BEGINNER_HELP).flatMap((entry) => [entry.title, ...entry.paragraphs]).join(" ");
    expect(text).not.toMatch(/\b(inventory|metadata|holding|quarantine|orphan|unreferenced|registered|evidence|clues?|scan root|candidate|recap|reconstruct|verified copy|Protected Zone|Recover\b)/i);
    expect(BEGINNER_HELP.recover.title).toBe("Recovery");
    expect(BEGINNER_HELP.backup.paragraphs.join(" ")).toContain("This can't be undone in Code Hangar. Safety archives and your backup are kept.");
    expect(BEGINNER_HELP.recover.paragraphs.join(" ")).toContain("This can't be undone in Code Hangar. Safety archives and your backup are kept.");
    expect(BEGINNER_HELP.recover.paragraphs.join(" ")).toContain("never overwrites a file that's already there");
    expect(BEGINNER_HELP.localAutomation.paragraphs.join(" ")).toContain("it isn't one-time: it works until you remove access");
  });

  it("explains where to choose a Second opinion default and where deleting happens", () => {
    // Tests run as the Connector build (MODE "test"), so this is the AI Connector text.
    const ai = BEGINNER_HELP.aiAssistance.paragraphs[0];
    expect(ai).toContain("set up General AI to explain your code");
    expect(ai).toContain("open Second opinion. Under Who answers? choose Off, Jev or General AI.");
    expect(BEGINNER_HELP.secondOpinion.title).toBe("Second opinion");
    expect(ai).not.toMatch(/Your AI tools|a compatible service or your own AI/);
    // Product contract: deleting happens in Review & clean too.
    expect(BEGINNER_HELP.safeManage.paragraphs[1]).toContain("Delete files in Review & clean to free up space.");
    expect(BEGINNER_HELP.safeManage.paragraphs[1]).toContain("restore them or delete them later in Recovery");
    expect(BEGINNER_HELP.backup.paragraphs[0]).toContain("Then Review & clean can delete the originals from the project, or move them into a recovery folder.");
  });

  it("gives every screen header the concept of that screen", () => {
    const start = appSource.indexOf("function workspaceHelpConcept(");
    const body = appSource.slice(start, appSource.indexOf("function WorkspaceConceptHelp(", start));
    expect(start).toBeGreaterThanOrEqual(0);
    const returned = [...body.matchAll(/return "([A-Za-z]+)";/g)].map((match) => match[1]);
    expect(returned.length).toBeGreaterThanOrEqual(13);
    for (const concept of returned) expect(Object.keys(BEGINNER_HELP)).toContain(concept);
    for (const [screen, concept] of [
      ['discoverView === "projects"', "findProjects"],
      ['discoverView === "lost"', "forgotten"],
      ['discoverView === "assets"', "unreferenced"],
      ['discoverView === "organize"', "storageOverview"],
      ['settingsView === "connector"', "aiAssistance"],
      ['settingsView === "learning"', "guides"]
    ]) {
      expect(body).toContain(`if (${screen}) return "${concept}";`);
    }
    expect(body).toContain('return "searchInside";');
    // Help & tutorials and AI assistance used to show the Project docs help.
    expect(body).not.toContain('return "context";');
    // System used to show the Overview's list help; Appearance had none.
    expect(body).toContain('if (settingsView === "advanced") return "advanced";');
    expect(body).toContain('if (settingsView === "appearance") return "appearance";');
  });

  it("names each new concept the way its screen does", () => {
    expect(BEGINNER_HELP.advanced.title).toBe("System");
    expect(BEGINNER_HELP.appearance.title).toBe("Appearance & startup");
    expect(BEGINNER_HELP.freeSpace.title).toBe("Free up space");
    expect(BEGINNER_HELP.appLists.title).toBe("AI app project lists");
    expect(BEGINNER_HELP.pastActions.title).toBe("Past actions");
    expect(BEGINNER_HELP.deletePermanently.title).toBe("Delete permanently");
    expect(BEGINNER_HELP.deletePermanently.paragraphs.join(" ")).toContain("This can't be undone in Code Hangar. Safety archives and your backup are kept");
    // Tests run as the Connector build, so these are the Connector-only entries.
    expect(BEGINNER_HELP.cliPairing.title).toBe("Code Hangar CLI");
    expect(BEGINNER_HELP.cliPairing.paragraphs.join(" ")).toContain("is never shown here");
    expect(BEGINNER_HELP.connectApp.title).toBe("Connect a supported AI app");
    expect(BEGINNER_HELP.jev.title).toBe("Jev");
  });

  it("puts each \"?\" on the concept its heading names, once per card", () => {
    const view = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
    const inspector = view("../views/InspectorView.tsx");
    expect(inspector.match(/<h3>File links<\/h3><ConceptHelp concept="connections" \/>/g)).toHaveLength(2);
    expect(projectHomeSource).toContain('<h3>Links in the open file</h3><ConceptHelp concept="linksInOpenFile" />');
    expect(settingsSource).toContain('label="Code Hangar CLI" trailing={<ConceptHelp concept="cliPairing" />}');
    expect(settingsSource).toContain('label="Connect a supported AI app" trailing={<ConceptHelp concept="connectApp" />}');
    expect(view("../views/DecisionProviderSettings.tsx")).toContain('<h3>Second opinion</h3><ConceptHelp concept="secondOpinion" />');
    expect(view("../views/ReviewImpactView.tsx")).toContain('<ConceptHelp concept={deleteOffered ? "freeSpace" : "backup"} />');
    const recovery = view("../views/RecoveryView.tsx");
    for (const concept of ["appLists", "pastActions", "deletePermanently"]) expect(recovery).toContain(`<ConceptHelp concept="${concept}" />`);
    // The Overview header already explains Code Hangar's list; the health card doesn't repeat it.
    expect(view("../views/OverviewView.tsx")).not.toContain('<ConceptHelp concept="inventory" />');
  });
});

describe("concept help follows what this copy can do", () => {
  it("describes no file actions once this copy is confirmed to have none", () => {
    for (const concept of ["recover", "backup", "freeSpace", "deletePermanently", "appLists", "pastActions"] as const) {
      const off = conceptHelpEntry(concept, false);
      expect(off.title).toBe("Not in this version");
      expect(off.paragraphs).toHaveLength(2);
      expect(off.paragraphs.join(" ")).not.toMatch(/\bRestore\b|Delete permanently|Delete files/);
      expect(conceptHelpEntry(concept, true)).toBe(BEGINNER_HELP[concept]);
      const pending = conceptHelpEntry(concept, null);
      expect(pending.title).toBe("File actions");
      expect(pending.paragraphs.join(" ")).toContain("hasn't confirmed");
    }
    // Review & clean keeps its cleanup check, so it keeps its title and first paragraph.
    const review = conceptHelpEntry("safeManage", false);
    expect(review.title).toBe("Review & clean");
    expect(review.paragraphs[0]).toBe(BEGINNER_HELP.safeManage.paragraphs[0]);
    expect(review.paragraphs[1]).not.toContain("Delete files in Review & clean");
    // Concepts that don't depend on file actions never change.
    expect(conceptHelpEntry("git", false)).toBe(BEGINNER_HELP.git);
    for (const entry of Object.values(FILE_ACTIONS_OFF_HELP_ENTRIES)) {
      expect(entry.paragraphs).toHaveLength(2);
      expect(entry.paragraphs.every((paragraph) => paragraph.trim().length >= 40)).toBe(true);
    }
  });

  it("gets the run-time answer from App, which provides it around the whole shell", () => {
    const help = readFileSync(new URL("../BeginnerHelp.tsx", import.meta.url), "utf8") as string;
    expect(help).toContain("conceptHelpEntry(concept, useContext(FileActionsHelpContext))");
    expect(appSource).toContain('const fileActions = mutationCapabilityCheck === "ready" ? mutationAvailable : null;');
    expect(appSource).toContain('<FileActionsHelpContext.Provider value={fileActions}>');
  });

  it("gives the headings that lacked one a \"?\" of their own", () => {
    const view = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
    expect(view("../views/OverviewView.tsx")).toContain('<ConceptHelp concept="recentFileChanges" />');
    expect(appSource).toContain('<Suspense fallback={null}><ConceptHelp concept="projects" /></Suspense>');
    const review = view("../views/ReviewImpactView.tsx");
    expect(review).toContain('<h3>What to check</h3>\n              <ConceptHelp concept="whatToCheck" />');
    expect(review).toContain('<h3>What to do next</h3>\n                  <ConceptHelp concept="nextStep" />');
    const inspector = view("../views/InspectorView.tsx");
    for (const concept of ["fileDetails", "exploreFile", "linksHere", "fileComments"]) expect(inspector).toContain(`<ConceptHelp concept="${concept}" />`);
    for (const [concept, title] of [
      ["recentFileChanges", "Recent file changes"],
      ["projects", "Projects"],
      ["whatToCheck", "What to check"],
      ["nextStep", "What to do next"],
      ["fileDetails", "File details"],
      ["exploreFile", "Explore this file"],
      ["linksHere", "Files that link here"],
      ["fileComments", "File comments"]
    ] as const) {
      expect(BEGINNER_HELP[concept].title).toBe(title);
    }
  });
});

describe("beginner review workflow", () => {
  it("keeps the unlock dialog and its actions opaque in both themes", () => {
    const surface = stylesSource.match(/\n\.change-access-dialog \{([^}]+)\}/)?.[1];
    const actions = stylesSource.match(/\n\.change-access-dialog \.change-review-actions \{([^}]+)\}/)?.[1];
    expect(surface).toContain("background: var(--surface)");
    expect(surface).toContain("color: var(--text)");
    expect(actions).toContain("background: var(--surface)");
    expect(actions).toContain("position: sticky");
    expect(actions).toContain("bottom: 0");
  });

  it("temporarily exposes the tour's navigation targets without saving new pane preferences", () => {
    expect(appSource).toContain("const leftPaneCollapsedForLayout = !tourActive && projectSidebarCollapsedForLayout(");
    expect(appSource).toContain("aria-expanded={tourActive || !sidebarCollapsed.projects}");
    expect(appSource).toContain("{tourActive || !sidebarCollapsed.projects ? (");
  });

  it("separates overview, current project files, conversations and older reviews", () => {
    for (const label of ["Overview", "Project files now", "AI conversations", "Saved from earlier reviews"]) {
      expect(recapSource).toContain(label);
    }
    expect(recapSource).toContain("How Code Hangar worked this out");
    expect(recapSource).toContain("Show technical source");
    expect(recapSource).toContain("<Suspense fallback=");
    expect(recapSource).toContain("Preparing AI explanation tools");
    expect(recapSource).toContain("Some earlier reviews are hidden.");
    expect(recapSource).toContain("projectReviewLedger(projectId, 100).catch(() => null)");
    expect(stylesSource).toContain("position: fixed");
    expect(stylesSource).toContain(".help-popover-panel");
    expect(stylesSource).toContain(".recap-ledger-warning");
  });

  it("keeps selected-text AI actions together in a labelled menu, without repeating Ctrl+C", () => {
    expect(contextMenuSource).toContain("context-menu-title");
    expect(contextMenuSource).toContain("context-menu-section");
    for (const label of [
      "AI tools for selected text",
      "Explain selected text with AI",
      "Check selected text for risks",
      "Suggest a change"
    ]) {
      expect(appSource).toContain(label);
    }
    // Menu review, 20 Nov: "Copy selected text" only repeated Ctrl+C.
    expect(appSource).not.toContain("Copy selected text");
  });

  it("keeps file discovery and safety tools available from contextual menus", () => {
    expect(appSource).toContain('label: "Show in File Explorer"');
    expect(appSource).toContain('section: "More tools"');
    expect(appSource).toContain('label: "Review & clean"');
    expect(projectHomeSource).toContain("onContextMenu: FileContextMenuHandler");
    expect(projectHomeSource).toContain("Right-click for more actions.");
  });

  it("requires an explicit project scope before connecting any AI surface", () => {
    expect(settingsSource).toContain("Step 1: Choose which projects the app may see");
    expect(settingsSource).toContain("projectIds.length === 0");
    expect(settingsSource).toContain("connectedAppRegister(host.host, projectIds)");
    expect(settingsSource).toContain("item.host === updated.host ? updated : item");
    expect(settingsSource).not.toContain("connectedAppRegister(host.host, [])");
    // Native/production demo exclusion is exercised by connector-acceptance.test.ts.
    // Supported-app registration, manual local tools and CLI pairing each receive
    // the same production-filtered project list. None may silently default to all.
    expect(appSource.match(/projects=\{connectorSettingsProjects\(projects\)\}/g)).toHaveLength(3);
  });

  it("shows connection failures on the affected app card with theme-aware error text", () => {
    expect(settingsSource).toContain('hostError?.host === host.host ? <p className="scan-error" role="alert">{hostError.message}</p>');
    expect(settingsSource.match(/setHostError\(\{ host: host.host, message: err instanceof Error/g)).toHaveLength(2);
    expect(stylesSource.match(/\n\.scan-error \{([^}]+)\}/)?.[1]).toContain("color: var(--error-text)");
    expect(stylesSource).toContain("--error-text: #9b1c1c");
    expect(stylesSource).toContain("--error-text: #ff9898");
    expect(settingsSource).toContain('ref={actionErrorRef} tabIndex={-1} className="scan-error" role="alert"');
    expect(settingsSource).toContain('ref={credentialCardRef} tabIndex={-1}');
    expect(settingsSource).toContain('target.scrollIntoView({ block: "center", inline: "nearest" })');
  });
});
