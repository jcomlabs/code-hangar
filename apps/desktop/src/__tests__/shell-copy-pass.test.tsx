// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { JourneyNavigation, PrimaryNavButtons } from "../PrimaryNavigation";
import { FileActionsHelpContext } from "../fileActionsHelp";
import { MomentStack } from "../moments";
import { scanProgressParts } from "../scanProgress";
import { scanTargetName, simpleScanReadout } from "../statusBarScan";
import type { ScanStatus } from "../types";
import { plainConfidenceLabel } from "../ui";
import ShellOpenModeDialog from "../views/ShellOpenModeDialog";
import { discoverViewLabel, SECTION_LABELS, settingsViewLabel } from "../workspaceRoute";

/** A running scan shaped the way the status bar receives it. */
function runningScan(overrides: Partial<ScanStatus> = {}): ScanStatus {
  const now = Date.now();
  return {
    jobId: "scan-copy-pass",
    state: "running",
    scanPhase: "scanning",
    scannedFiles: 42_000,
    indexedDocuments: 0,
    startedAtMs: now - 10_000,
    updatedAtMs: now,
    lastProgressAtMs: now,
    estimatedTotalFiles: 100_000,
    estimatedTotalBytes: 1024,
    partial: false,
    rootIds: [1],
    rootPaths: ["C:\\Work\\Payments API"],
    currentPath: null,
    error: null,
    message: "Scanning.",
    ...overrides
  };
}

/** The readout exactly as App.tsx builds it: scanProgressParts feeds simpleScanReadout. */
function readoutFor(status: ScanStatus, target: string | null) {
  const parts = scanProgressParts(status);
  return simpleScanReadout({ status, percent: parts.percent, timeText: parts.timeText, target });
}

const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
// The on-demand dialogs App mounts: the shared confirmation, and the startup
// question after an action that didn't finish.
const appDialogsSource = readFileSync(new URL("../views/AppDialogs.tsx", import.meta.url), "utf8") as string;
const recoveryRequiredSource = readFileSync(new URL("../views/RecoveryRequiredDialog.tsx", import.meta.url), "utf8") as string;
const noop = () => undefined;

function everyControlHasHelp(html: string) {
  const controls = [...html.matchAll(/<button\b[^>]*>/g)];
  expect(controls.length).toBeGreaterThan(0);
  for (const control of controls) expect(control[0], control[0]).toMatch(/data-help="[^"]{20,}"/);
}

describe("one naming table for destinations", () => {
  it("uses the voice-guide names for sections, tools and Settings tabs", () => {
    expect(SECTION_LABELS).toEqual({ projects: "Projects", review: "Review & clean", recovery: "Recovery", settings: "Settings" });
    expect(discoverViewLabel("projects")).toBe("Find projects");
    expect(discoverViewLabel("search")).toBe("Search inside files");
    expect(settingsViewLabel("folders")).toBe("Project folders");
    expect(settingsViewLabel("protection")).toBe("Protected files");
    expect(settingsViewLabel("advanced")).toBe("System");
    // One name for the moved-setting page: the status text and the title agree.
    expect(settingsViewLabel("models")).toBe("This setting has moved");
  });

  it("renders the top navigation and both sub-navigations from that table, with help on every control", () => {
    const top = renderToStaticMarkup(createElement(PrimaryNavButtons, {
      primaryView: "overview", onOverview: noop, onDiscover: noop, onRecovery: noop, onSettings: noop
    }));
    for (const label of ["Projects", "Review &amp; clean", "Recovery", "Settings"]) expect(top).toContain(`<span>${label}</span>`);
    expect(top).not.toContain("reversible operation");
    everyControlHasHelp(top);

    const projects = renderToStaticMarkup(createElement(JourneyNavigation, {
      primaryView: "overview", discoverView: "projects", hasProject: false, onOverview: noop, onDiscover: noop, onReview: noop
    }));
    for (const label of ["Overview", "Find projects", "Search inside files", "Forgotten projects"]) expect(projects).toContain(`>${label}</button>`);
    expect(projects).not.toMatch(/sessions|Document search/i);
    everyControlHasHelp(projects);

    const review = renderToStaticMarkup(createElement(JourneyNavigation, {
      primaryView: "discover", discoverView: "organize", hasProject: false, onOverview: noop, onDiscover: noop, onReview: noop
    }));
    for (const label of ["Cleanup check", "Storage overview", "Files with no known links", "Duplicate files"]) expect(review).toContain(`>${label}</button>`);
    // The first tab can't open without a project. It says what to do instead of
    // staying silent, and it is not `disabled`: Tab skips a disabled button, so a
    // person on the keyboard would never reach the sentence.
    expect(review).toMatch(/<button[^>]*aria-disabled="true"[^>]*data-help="Pick a project in the sidebar first\."/);
    expect(review).not.toContain('disabled=""');
    everyControlHasHelp(review);
  });

  it("pressing Cleanup check without a project says why, and opens nothing", () => {
    const opened: string[] = [];
    const reasons: string[] = [];
    const firstTab = (hasProject: boolean) => {
      const nav = JourneyNavigation({
        primaryView: "discover", discoverView: "organize", hasProject,
        onOverview: () => opened.push("overview"), onDiscover: noop, onReview: () => opened.push("review"),
        onUnavailable: (reason) => reasons.push(reason)
      });
      const children = (nav.props as { children: unknown[] }).children;
      return (children[0] as { props: { onClick: () => void; "aria-disabled"?: boolean } }).props;
    };

    const blocked = firstTab(false);
    expect(blocked["aria-disabled"]).toBe(true);
    blocked.onClick();
    expect(opened).toEqual([]);
    expect(reasons).toEqual(["Pick a project in the sidebar first."]);

    const ready = firstTab(true);
    expect(ready["aria-disabled"]).toBeUndefined();
    ready.onClick();
    expect(opened).toEqual(["review"]);
    expect(reasons).toHaveLength(1);
  });

  it("gives Review & clean tools the Review & clean eyebrow instead of the Projects one", () => {
    const eyebrow = appSource.slice(appSource.indexOf("function workspaceEyebrow"), appSource.indexOf("function workspaceTitle"));
    expect(eyebrow).toContain("workspaceSection(view, discoverView)");
    expect(eyebrow).not.toContain("Saved project information");
    expect(appSource).toContain("{workspaceEyebrow(primaryView, discoverView)}");
  });

  it.each([
    [true, "Restore files you moved, or delete them permanently."],
    [false, "View any past activity. Restore and delete are unavailable in this version."],
    [null, "Check the status of Recovery and see any past activity."]
  ] as const)("the Recovery navigation help reflects file actions = %s", (availability, guidance) => {
    const html = renderToStaticMarkup(createElement(FileActionsHelpContext.Provider, { value: availability },
      createElement(PrimaryNavButtons, { primaryView: "recovery", onOverview: noop, onDiscover: noop, onRecovery: noop, onSettings: noop })
    ));
    expect(html).toContain(`data-help="${guidance}"`);
  });
});

describe("status bar scan readout in Simple view", () => {
  const base = { state: "running", scanPhase: "scanning", scannedFiles: 1240, partial: false };

  it("shows the time left from the real scan progress, and never reaches 100% while running", () => {
    // Built from scanProgressParts, the same shape App.tsx passes in.
    expect(readoutFor(runningScan(), "Payments API")).toMatch(/^Scanning Payments API… 42% · about \d+s left$/);
    expect(readoutFor(runningScan({ scannedFiles: 20_000 }), null)).toMatch(/^Scanning… 20% · about \d+s left$/);
    expect(readoutFor(runningScan({ scannedFiles: 99_950 }), "A")).toMatch(/^Scanning A… 99% · about \d+s left$/);
    // Without an estimate there is no time left to show, only the count so far.
    expect(readoutFor(runningScan({ estimatedTotalFiles: null, scannedFiles: 1240 }), "A")).toBe("Scanning A… 1,240 files so far");
    // Elapsed time ("10s so far") is never dressed up as time left.
    expect(simpleScanReadout({ status: base, percent: 99.9, timeText: "10s so far", target: null })).toBe("Scanning… 99%");
  });

  it("uses the plain step names and keeps technical words out", () => {
    expect(simpleScanReadout({ status: { ...base, scanPhase: "estimating" }, percent: null, timeText: "", target: "A" })).toBe("Counting files in A…");
    expect(simpleScanReadout({ status: { ...base, scanPhase: "persisting" }, percent: null, timeText: "", target: "A" })).toBe("Saving results for A…");
    expect(simpleScanReadout({ status: { ...base, scanPhase: "finalizing" }, percent: null, timeText: "", target: "A" })).toBe("Adding up folder sizes for A…");
    for (const phase of ["estimating", "scanning", "persisting", "finalizing"]) {
      const text = simpleScanReadout({ status: { ...base, scanPhase: phase }, percent: 12, timeText: "about 1m left", target: "A" });
      expect(text).not.toMatch(/SQLite|thread|bottleneck|items\/s|metadata|inventory/i);
    }
  });

  it("reads a stop and an unfinished scan honestly", () => {
    expect(simpleScanReadout({ status: { ...base, state: "cancelling" }, percent: 50, timeText: "", target: "A" }))
      .toBe("Stopping the scan of A… What's already read is kept.");
    expect(readoutFor(runningScan({ partial: true, scannedFiles: 1240 }), "A")).toBe("Scanning A… at least 1,240 files so far");
  });

  it("names the scanned project instead of a root id", () => {
    const projects = [{ name: "Alpha", scanRootId: 3 }, { name: "Beta", scanRootId: 4 }];
    expect(scanTargetName({ rootIds: [3], rootPaths: ["C:\\Work\\Alpha"] }, projects)).toBe("Alpha");
    expect(scanTargetName({ rootIds: [3, 4], rootPaths: ["C:\\Work\\Alpha", "C:\\Work\\Beta"] }, projects)).toBe("2 projects");
    expect(scanTargetName({ rootIds: [9], rootPaths: ["C:\\Work\\Gamma"] }, projects)).toBe("Gamma");
  });

  it("keeps the detailed readout for Detailed view and lets the readout reopen Find all my projects", () => {
    const footer = appSource.slice(appSource.indexOf("<footer\n        className={["), appSource.indexOf('<span className="statusbar-action-slot">'));
    expect(footer).toContain("{advancedMode ? (");
    expect(footer).toContain("simpleScanReadout({");
    expect(footer).toContain("onClick={() => setDeepScanOverlayVisible(true)}");
    expect(footer).toContain('deepScanProgress && deepScanProgress.phase !== "done"');
  });
});

describe("confidence scale", () => {
  it("uses Sure · Very likely · Maybe · Can't tell", () => {
    // The words are written exactly as on the scale (ui.tsx CONFIDENCE_SCALE),
    // so every screen shows the same capitalised word.
    expect(plainConfidenceLabel("High", "link")).toBe("Link: Sure");
    expect(plainConfidenceLabel("Medium", "project match")).toBe("Project match: Very likely");
    expect(plainConfidenceLabel("Low", "folder match")).toBe("Folder match: Maybe");
    expect(plainConfidenceLabel(null, "link")).toBe("Link: Can't tell");
  });

  it("never calls a hint sure", () => {
    for (const subject of ["local signal", "signal", "candidate match"]) {
      expect(plainConfidenceLabel("High", subject)).not.toMatch(/sure$/i);
      expect(plainConfidenceLabel("High", subject)).toMatch(/Very likely$/);
    }
    for (const value of ["High", "Medium", "Low", null]) {
      expect(plainConfidenceLabel(value, "local signal")).not.toMatch(/Strong|Weak|Possible|signal/);
    }
  });
});

describe("opening an unknown folder from Windows", () => {
  it("offers three plain choices, each with help", () => {
    const html = renderToStaticMarkup(createElement(ShellOpenModeDialog, {
      inspection: {
        inputPath: "C:\\Work\\Demo\\src",
        targetKind: "folder",
        knownProjectRoot: null,
        viewerRoot: "C:\\Work\\Demo\\src",
        automaticProjectRoot: "C:\\Work\\Demo"
      } as never,
      onChoose: noop
    }));
    expect(html).toContain("Read it in Viewer");
    expect(html).toContain("Nothing is scanned or added to your projects.");
    expect(html).not.toContain("Open in Viewer");
    expect(html).toContain("Add it as a project");
    expect(html).toContain("Pick the project folder myself");
    expect(html).toContain("Nothing is added or scanned until you choose.");
    expect(html).not.toMatch(/aggregate|correlate|detected root|registered/i);
    everyControlHasHelp(html);
  });

  it("lets the Viewer banner add the folder through the ordinary add-and-scan path", () => {
    const banner = appSource.slice(appSource.indexOf('<div className="investigation-banner viewer-mode-banner"'), appSource.indexOf("{investigation ? ("));
    expect(banner).toContain("Add to my projects");
    expect(banner).toContain("Exit Viewer");
    expect(banner).not.toContain("project catalog");
    const add = appSource.slice(appSource.indexOf("const addShellViewerToProjects = useCallback"), appSource.indexOf("const paletteCommands = useMemo"));
    expect(add).toContain("await closeShellViewerSession(session, false)");
    expect(add).toContain("await api.rootsAdd(folder)");
    expect(add).toContain("await startInventoryForRoots([root.id])");
    // Nothing is added when Viewer could not be closed cleanly: the guard exists and
    // returns before the folder is added.
    const guard = add.indexOf("if (!closed)");
    expect(guard, "the Viewer-close guard is gone").toBeGreaterThan(-1);
    expect(add.indexOf("return;", guard)).toBeGreaterThan(guard);
    expect(add.indexOf("return;", guard)).toBeLessThan(add.indexOf("await api.rootsAdd(folder)"));
  });
});

describe("interrupted action at startup", () => {
  const dialog = recoveryRequiredSource.slice(recoveryRequiredSource.indexOf("function unfinishedActionLabel"));

  it("reads the unfinished action in plain words and keeps raw ids for Detailed view", () => {
    expect(dialog).toContain("An earlier action didn't finish");
    expect(dialog).toContain("{unfinishedActionLabel(operation.kind)}");
    expect(dialog).toContain("{unfinishedActionStatus(operation.status)}");
    expect(dialog).toContain("{showTechnical ? ` · Reference for support: #${operation.id}");
    expect(dialog).not.toContain("<strong>{operation.kind}</strong>");
    expect(dialog).not.toMatch(/journal|Freeze for now|Recovery required|Roll back|disguised/);
  });

  it("keeps both choices and says undo never continues the old action", () => {
    expect(dialog).toContain("onClick={onRollback}");
    expect(dialog).toContain("onClick={onFreeze}");
    expect(dialog).toContain("Undo the unfinished action");
    expect(dialog).toContain("Decide later");
    expect(dialog).toContain("never continues the old action");
    expect(dialog).toContain("stay off until the unfinished action is undone");
    expect(appSource).toContain("Decide now");
    expect(appSource).toContain("showTechnical={advancedMode}");
  });
});

describe("confirmations", () => {
  it("lets a confirmation name its cancel button and uses Keep working on close", () => {
    expect(appDialogsSource).toContain("cancelLabel = \"Cancel\",");
    expect(appDialogsSource).toContain("{cancelLabel}");
    expect(appSource).toContain("cancelLabel={confirmRequest.cancelLabel}");
    expect(appSource).toContain('cancelLabel: "Keep working"');
  });

  it("confirms removals from Code Hangar calmly, but still asks the person to accept that notes and review marks are erased", () => {
    // Removing a project from the list erases its review marks and saved
    // reviews, and its notes and comments unless the person keeps them. Both
    // list removals (by folder and by project) ask through the Remove from Code
    // Hangar dialog, which offers keep-or-delete and makes the person tick a box
    // naming whatever is erased for good (remove-from-list-dialog.test.tsx).
    expect(appSource.split("await requestListRemoval(")).toHaveLength(3);
    expect(appSource).not.toContain('acknowledgeLabel: "I understand my notes, comments and review marks for this project, and what was saved from its earlier reviews, will be erased. Its folder and files stay on my PC."');
    const listDialog = readFileSync(new URL("../views/RemoveFromListDialog.tsx", import.meta.url), "utf8") as string;
    expect(listDialog).toContain("const blocked = counting || (acknowledgement !== null && !acknowledged);");
    expect(listDialog).toContain("disabled={blocked}");
    expect(listDialog).toContain('className="primary-button"');
    expect(appSource).not.toContain('{ confirmLabel: "Remove from Code Hangar", tone: "primary" }');
    expect(appSource).not.toContain('{ confirmLabel: "Unregister folder", tone: "danger" }');
    expect(appSource).not.toContain('{ confirmLabel: "Remove from Code Hangar", tone: "danger" }');
    expect(appSource).not.toContain("I understand this changes local data and I have checked the target above.");
    // The dialog shows the checkbox, and keeps the button off until it is ticked,
    // whenever a caller names a loss, whatever the tone.
    const dialog = appDialogsSource.slice(appDialogsSource.indexOf("function ConfirmActionDialog"), appDialogsSource.indexOf("function CommandDialog"));
    expect(dialog).toContain('const needsAcknowledgement = tone === "danger" || Boolean(acknowledgeLabel);');
    expect(dialog).toContain("{needsAcknowledgement ? (");
    expect(dialog).toContain("disabled={needsAcknowledgement && !acknowledged}");
    // The menu help says there is a choice for the notes, not only what stays.
    expect(appSource.split("Its folder and files stay where they are. You choose whether to keep your notes and comments.")).toHaveLength(3);
    expect(appSource).not.toContain("your notes, comments and review marks for it are erased.");
  });

  it("tells the person that closing now is what throws unsaved changes away", () => {
    const guard = readFileSync(new URL("../useNativeCloseGuard.ts", import.meta.url), "utf8") as string;
    expect(guard).toContain("If you close now, ");
    expect(guard).not.toContain("They are");
  });
});

describe("sidebar project list", () => {
  it("shows eight projects before Show all and keeps the filter for a single project", () => {
    expect(appSource).toContain("const PROJECT_LIST_PREVIEW_LIMIT = 8;");
    expect(appSource).toContain("{displayedProjects.length > 0 ? (\n                  <div className=\"project-list-toolbar\"");
    expect(appSource).toContain("onClick={() => setProjectListExpanded(true)}");
    expect(appSource).toContain("Show fewer");
  });
});

describe("moments", () => {
  it("gives the next-step and close buttons hover help", () => {
    const html = renderToStaticMarkup(createElement(MomentStack, {
      moments: [{ id: 1, title: "Scan finished", detail: "Scanning only reads your files.", action: { label: "Open the project", run: noop } }],
      onDismiss: noop,
      reduceMotion: true
    }));
    everyControlHasHelp(html);
    expect(html).toContain("Open the project");
  });
});
