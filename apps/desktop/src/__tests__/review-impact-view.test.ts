// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { OperationPlan, ProjectSummary } from "../types";
import {
  ReviewImpactView,
  SAFE_MANAGE_RISK_GUIDE,
  cleanupCheckWaitsForPause,
  cleanupCheckWaitsForScan,
  cleanupNextStep,
  privateNeverDeletedLine,
  protectionTagLabel,
  reviewConfidenceLabel,
  riskTierVisibility,
  safeManageActionState,
  safeManageAdvancedPrompt,
  safeManageAttentionCounts,
  SPACE_ESTIMATE_NOTE,
  sensitiveProtectedRows,
  spaceEstimateLabel
} from "../views/ReviewImpactView";
import { formatBytes } from "../ui";
import { backendErrorParagraph } from "../backendMessage";

const reviewImpactSource = readFileSync(new URL("../views/ReviewImpactView.tsx", import.meta.url), "utf8");
/** The visible text: a word explained on hover (<Term>) keeps its words, without its hidden description. */
const withoutTerms = (html: string) => html.replace(/<span class="term"[^>]*>([^<]*)<\/span><span id="[^"]+" hidden="" style="display:none">[^<]*<\/span>/g, "$1");

describe("backup then move prerequisites", () => {
  it("cannot offer a move without a backup made for this check", () => {
    const state = safeManageActionState({ planReady: true, backupId: null, busy: false });
    expect(state.backupDisabled).toBe(false);
    expect(state.moveDisabled).toBe(true);
    expect(state.moveHelp).toContain("A move needs a backup made for this check");
  });

  it("offers the move once the backup exists, with no separate unlock step", () => {
    // Product contract: Back up… and Move to recovery folder… each ask
    // for their own one-use permission when pressed, so readiness depends only
    // on the check and the backup, never on a pre-issued token.
    const state = safeManageActionState({ planReady: true, backupId: 31, busy: false });
    expect(state.backupReady).toBe(true);
    expect(state.moveDisabled).toBe(false);
    expect(state.nextStep).toContain("move them to a recovery folder");
    expect(reviewImpactSource).not.toContain("Unlock one action");
  });

  it("keeps an absent check and an ongoing action unavailable regardless of cached IDs", () => {
    for (const state of [
      safeManageActionState({ planReady: false, backupId: 31, busy: false }),
      safeManageActionState({ planReady: true, backupId: 31, busy: true })
    ]) {
      expect(state.backupDisabled).toBe(true);
      expect(state.moveDisabled).toBe(true);
    }
  });

  it("waits for the link check and for an out-of-date check, and says what to press", () => {
    for (const state of [
      safeManageActionState({ planReady: true, backupId: 31, busy: false, linksComplete: false }),
      safeManageActionState({ planReady: true, backupId: 31, busy: false, planStale: true })
    ]) {
      expect(state.backupDisabled).toBe(true);
      expect(state.moveDisabled).toBe(true);
      expect(state.moveHelp).toContain("Check again");
      expect(state.backupHelp).toContain("Check again");
    }
  });
});

describe("Review & clean move-to-recovery-folder truth", () => {
  it("does not present the move as a permanent delete or promise freed space", () => {
    expect(reviewImpactSource).toContain("Anything that can't be moved safely stays where it is");
    expect(reviewImpactSource).toContain("Moved files keep using space until you delete them permanently in Recovery");
    expect(reviewImpactSource).toContain("your backup is kept separately");
    expect(reviewImpactSource).toContain("{linksComplete ? SPACE_ESTIMATE_NOTE :");
    expect(SPACE_ESTIMATE_NOTE).toBe("About how much space cleaning this up could free. Shared, private and protected files aren't counted.");
    expect(reviewImpactSource).not.toContain("recovered safely");
    expect(reviewImpactSource).not.toContain("Removing a folder empties it fully");
    expect(reviewImpactSource).not.toContain("Finish removing");
  });

  it("says private and protected files are only left out of the estimate, and that the backup includes them", () => {
    expect(reviewImpactSource).toContain("<Term help={TERM_HELP.privateAndProtected}>Private and protected files</Term> aren't in the estimate");
    expect(reviewImpactSource).not.toContain("Protected bytes excluded");
    expect(reviewImpactSource).toContain("This backup will include {plural(protectedInScope, \"private or protected file\")}");
  });

  it("never shows a space number while the link check is still running", () => {
    expect(reviewImpactSource).toContain("linksComplete ? <CountUp value={operationPlan.recoverableBytes.total} startFrom={0} format={(bytes) => spaceEstimateLabel(bytes, operationPlan.recoverableBytes.partial)} /> : \"Not known yet\"");
    expect(spaceEstimateLabel(1024, true)).toBe("at least 1.0 KB");
    expect(spaceEstimateLabel(1024, false)).toBe("about 1.0 KB");
    expect(spaceEstimateLabel(1024, false)).toBe(`about ${formatBytes(1024)}`);
    expect(spaceEstimateLabel(0, false)).toBe("0 B");
  });

  it("keeps the Details tab local instead of switching the whole app to Detailed view", () => {
    expect(reviewImpactSource).not.toContain("setAdvancedMode");
  });
});

describe("Review & clean next step", () => {
  const none = { shared: 0, dependents: 0, sensitiveProtected: 0, gitWarnings: 0 };
  const base = { linksComplete: true, partial: false, counts: none, backupReady: false, mutationAvailable: true };

  it("after a finished move, points to Recovery and makes another backup wait for Check again", () => {
    const done = cleanupNextStep({ ...base, backupReady: true, moved: true });
    expect(done.action).toBe("recovery");
    expect(done.detail).toContain("restore them or delete them permanently in Recovery");
    const afterMove = safeManageActionState({ planReady: true, backupId: null, busy: false, planStale: true });
    expect(afterMove.backupDisabled).toBe(true);
    expect(afterMove.nextStep).toBe("Next: press Check again.");
  });

  it("waits for the link check before anything else", () => {
    expect(cleanupNextStep({ ...base, linksComplete: false, counts: { ...none, dependents: 3 } }).action).toBe("recheck");
  });

  it("points at what could break, then shared, then private files, then Git notes", () => {
    expect(cleanupNextStep({ ...base, counts: { ...none, dependents: 1, shared: 2 } }).title).toBe("Next: look at the 1 link that would break");
    expect(cleanupNextStep({ ...base, counts: { ...none, shared: 2, sensitiveProtected: 1 } }).title).toBe("Next: look at the 2 shared files");
    expect(cleanupNextStep({ ...base, counts: { ...none, sensitiveProtected: 1 } }).detail).toContain("anyone who can open the backup folder can read them");
    expect(cleanupNextStep({ ...base, counts: { ...none, gitWarnings: 2 } }).title).toBe("Next: read the 2 Git notes");
  });

  it("chains check, backup and move without ever calling anything safe to delete", () => {
    const backup = cleanupNextStep(base);
    expect(backup.action).toBe("backup");
    expect(backup.detail).toContain("nothing happens unless you choose");
    expect(cleanupNextStep({ ...base, backupReady: true }).action).toBe("move");
    expect(cleanupNextStep({ ...base, partial: true }).action).toBe("recheck");
    expect(cleanupNextStep({ ...base, mutationAvailable: false }).action).toBeNull();
    for (const step of [backup, cleanupNextStep({ ...base, backupReady: true }), cleanupNextStep({ ...base, mutationAvailable: false })]) {
      expect(`${step.title} ${step.detail}`.toLowerCase()).not.toContain("safe to delete");
    }
  });
});

describe("Review & clean detail prompt", () => {
  it("offers a local action when Simple view keeps the counts short", () => {
    expect(safeManageAdvancedPrompt(false)).toEqual({
      buttonLabel: "Show every path and reason",
      note: "Counts stay short here. Details lists every path, only for groups with findings."
    });
  });

  it("does not render a redundant prompt once advanced details are visible", () => {
    expect(safeManageAdvancedPrompt(true)).toBeNull();
  });
});

describe("Safe Manage risk summary", () => {
  it("keeps all five tiers scannable while preserving their review guidance", () => {
    expect(SAFE_MANAGE_RISK_GUIDE.map((entry) => entry.tier)).toEqual(["green", "yellow", "orange", "red", "black"]);
    expect(SAFE_MANAGE_RISK_GUIDE.every((entry) => entry.summary.length < entry.detail.length)).toBe(true);
  });

  it("gives visual weight only to tiers with findings", () => {
    const visibility = riskTierVisibility([
      { tier: "green", count: 0, physicalBytes: 0 },
      { tier: "yellow", count: 2, physicalBytes: 2048 },
      { tier: "red", count: 0, physicalBytes: 0 }
    ]);

    expect(visibility.active.map((tier) => tier.tier)).toEqual(["yellow"]);
    expect(visibility.clearCount).toBe(2);
  });

  it("labels confidence on the shared scale and includes unknown findings when present", () => {
    expect(reviewConfidenceLabel({ high: 1, medium: 2, low: 3, unknown: 4 })).toBe("1 sure · 2 very likely · 3 maybe · 4 can't tell");
    expect(reviewConfidenceLabel({ high: 1, medium: 0, low: 0, unknown: 0 })).toBe("1 sure · 0 very likely · 0 maybe");
  });

  it("names every group in words and keeps the colours as a hint only", () => {
    expect(SAFE_MANAGE_RISK_GUIDE.map((entry) => entry.label)).toEqual(["Temporary files", "Build and packages", "Generated, check first", "Shared", "Private or protected"]);
    expect(SAFE_MANAGE_RISK_GUIDE.every((entry) => !/\b(green|yellow|orange|red|black)\b/i.test(entry.label))).toBe(true);
    expect(SAFE_MANAGE_RISK_GUIDE.find((entry) => entry.tier === "black")?.detail).toContain("a backup and move include them after a warning");
  });
});

describe("Safe Manage attention summary", () => {
  it("keeps all category counts available before expanding detailed paths", () => {
    expect(safeManageAttentionCounts({
      sharedAssets: [{ nodeId: 1, path: "model.gguf", displayName: "model.gguf", referencedBy: [], confidence: "high" }],
      danglingAfter: [{ referrerNodeId: 2, path: "workflow.json", missingPath: "model.gguf", crossProject: true, projectId: 2, projectName: "Other", dependencyKind: "workflow", confidence: "high" }],
      gitWarnings: []
    }, 3)).toEqual({
      shared: 1,
      dependents: 1,
      brokenLinks: 0,
      sensitiveProtected: 3,
      gitWarnings: 0
    });
  });
});

describe("Safe Manage protection rows", () => {
  it("merges sensitive and protected signals for the same path", () => {
    expect(sensitiveProtectedRows(
      [{ nodeId: 1, path: ".env", signature: "dotenv" }],
      [
        { nodeId: 1, path: ".ENV", level: "NO_PREVIEW" },
        { nodeId: 2, path: ".git", level: "NO_PREVIEW" }
      ]
    )).toEqual([
      {
        primary: ".env",
        segments: [
          { text: "sensitive", tone: "tag" },
          { text: "NO_PREVIEW", tone: "tag" }
        ]
      },
      {
        primary: ".git",
        segments: [{ text: "NO_PREVIEW", tone: "tag" }]
      }
    ]);
  });

  it("shows protection codes in words, keeping the raw codes for the merge", () => {
    expect(protectionTagLabel("sensitive")).toBe("private");
    expect(protectionTagLabel("NO_PREVIEW")).toBe("protected: contents hidden");
    expect(protectionTagLabel("no_preview")).toBe("protected: contents hidden");
    expect(protectionTagLabel("custom_rule")).toBe("protected (custom_rule)");
    expect(reviewImpactSource).toContain("text: protectionTagLabel(segment.text)");
  });

  it("does not duplicate repeated policy tags", () => {
    expect(sensitiveProtectedRows(
      [
        { nodeId: 1, path: "secrets\\token.txt", signature: "token" },
        { nodeId: 1, path: "secrets/token.txt", signature: "token" }
      ],
      []
    )).toHaveLength(1);
  });
});

describe("Review & clean renders one chained flow", () => {
  const noop = () => undefined;
  const plan = {
    planId: "preview-17-1", schema: "operation_plan/1", createdAt: "2026-09-24T12:00:00Z",
    target: { nodeId: 17, projectId: 17, kind: "project", path: "C:\\synthetic\\Demo", displayName: "Demo" },
    actionLabel: "Read-only local review", items: [],
    recoverableBytes: { owned: 4096, orphanedOnRemoval: 1024, total: 5120, partial: false },
    sharedAssets: [], danglingAfter: [], danglingTruncated: false, sensitiveFiles: [], protectedHits: [], gitWarnings: [],
    confidenceSummary: { high: 0, medium: 0, low: 0, unknown: 0 },
    recommendedAction: "Synthetic backend note.", readOnlyPreview: true, planStale: false, partialFootprint: false,
    relationshipEvidenceComplete: true, externalServicesUnaffected: true, targetFingerprint: "fingerprint-demo",
    mutationScope: { fileCount: 10, fileBytes: 4096, protectedFileCount: 2, protectedFileBytes: 64, retainedCount: 0, retainedPaths: [] }
  } as OperationPlan;
  const project = { id: 17, name: "Demo", path: "C:\\synthetic\\Demo", source: "scan", contextCount: 1, pinned: false, scanState: "scanned" } as ProjectSummary;
  const props = {
    planTargetNode: null, setPlanTargetNode: noop, selectedProject: project, selectedProjectId: 17, preview: null,
    planJobId: null, planJobStatus: null, planLoading: false, operationPlan: plan, setOperationPlan: noop,
    riskReport: null, setRiskReport: noop, reportLoading: false, advancedMode: false, mutationAvailable: true,
    mutationBackupId: null, mutationBackupLevel: "standard" as const, setMutationBackupLevel: noop,
    mutationAllowSameVolume: false, mutationIncludeProtected: true, setMutationAllowSameVolume: noop,
    mutationBusy: false, mutationMessage: null, mutationProgress: null, cancelMutation: noop, lastMutationMove: null,
    setPlanJobId: noop, setPlanJobStatus: noop, setPlanLoading: noop, setStatusText: noop,
    buildPreviewPlan: noop, cancelPreviewPlan: noop, exportRiskReport: noop, runMutationBackup: noop, runMutationMove: noop,
    selectProject: noop, showDiscover: noop, showRecovery: noop, setOrphanScope: noop, setOrphanMode: noop, setOrphanAutoRunSeq: noop
  };
  const render = (overrides: Partial<Parameters<typeof ReviewImpactView>[0]> = {}) =>
    renderToStaticMarkup(createElement(ReviewImpactView, { ...props, ...overrides }));

  // Live walk of 27 and 28 Nov 2026 on a real catalogue: the check was refused because
  // another project folder wasn't read to the end, and the page had no way forward.
  describe("a refused check says why and offers the way forward", () => {
    const dbSource = readFileSync(new URL("../../../../crates/hangar-db/src/lib.rs", import.meta.url), "utf8") as string;
    const RESCAN_NEXT = "Let that scan finish, or re-scan {path}, then try again.";
    const PAUSE_NEXT = "Scanning it again reads the same part. To check your other projects, pause {path} in Settings › Project folders; links from the part of it that wasn't read aren't counted while it's paused.";
    // A Windows path as the backend writes it, backslashes included.
    const FOLDER = ["D:", "Work", "big-project"].join(String.fromCharCode(92));
    /** The refusal as hangar-db writes it, through the presenter the page uses. */
    const refusal = (next: string, reason: string) => {
      const start = dbSource.indexOf("Code Hangar can't work out file links yet because {path} isn't up to date: {reason}.");
      expect(start).toBeGreaterThan(-1);
      const template = dbSource.slice(start, dbSource.indexOf('"', start));
      expect(template.endsWith("Nothing changed. {next}")).toBe(true);
      expect(dbSource).toContain(`format!("${next}")`);
      const text = template.replace("{next}", next).replace("{reason}", reason).split("{path}").join(FOLDER);
      return backendErrorParagraph(text, "run the cleanup check", { unchanged: "Nothing changed." });
    };
    const stopped = refusal(RESCAN_NEXT, "its scan is still running or stopped before the end");
    const tooMany = refusal(PAUSE_NEXT, "it has more items than Code Hangar reads in one scan");
    const callbacks = { onRescanAllFolders: noop, onOpenProjectFolders: noop };

    it("shows the reason as an alert in place of 'Not checked yet'", () => {
      const html = render({ operationPlan: null, planFailure: stopped, ...callbacks });
      expect(html).toContain('role="alert"');
      expect(html).toContain(FOLDER);
      expect(html).toContain("Couldn’t check");
      expect(html).not.toContain("Not checked yet. Press");
      // No reason while a check runs, and none once a check exists.
      expect(render({ operationPlan: null, planLoading: true, planFailure: stopped, ...callbacks })).not.toContain('role="alert"');
      expect(render({ planFailure: stopped, ...callbacks })).not.toContain('role="alert"');
    });

    it("a scan that stopped offers one scan of every folder", () => {
      expect(cleanupCheckWaitsForScan(stopped)).toBe(true);
      expect(cleanupCheckWaitsForPause(stopped)).toBe(false);
      const html = render({ operationPlan: null, planFailure: stopped, ...callbacks });
      expect(html).toContain("Re-scan all project folders");
      expect(html).not.toContain("Open Project folders");
    });

    it("a folder with too many items offers Project folders, never a re-scan that would loop", () => {
      expect(cleanupCheckWaitsForPause(tooMany)).toBe(true);
      expect(cleanupCheckWaitsForScan(tooMany)).toBe(false);
      const html = render({ operationPlan: null, planFailure: tooMany, ...callbacks });
      expect(html).toContain("Open Project folders");
      expect(html).not.toContain("Re-scan all project folders");
      // The cost of pausing is said with it.
      expect(tooMany).toContain("links from the part of it that wasn't read aren't counted while it's paused");
      expect(html).toContain("links from the part of it that wasn");
      // A folder whose own name holds "re-scan" doesn't turn it into the other refusal.
      const named = tooMany.split(FOLDER).join(`${FOLDER}-re-scan`);
      expect(cleanupCheckWaitsForPause(named)).toBe(true);
      expect(cleanupCheckWaitsForScan(named)).toBe(false);
    });

    it("offers nothing without the callbacks, or for another failure", () => {
      const viewer = render({ operationPlan: null, planFailure: stopped });
      expect(viewer).toContain('role="alert"');
      expect(viewer).not.toContain("Re-scan all project folders");
      expect(render({ operationPlan: null, planFailure: tooMany })).not.toContain("Open Project folders");
      const other = render({ operationPlan: null, planFailure: "Couldn't run the cleanup check. Nothing changed.", ...callbacks });
      expect(other).not.toContain("Re-scan all project folders");
      expect(other).not.toContain("Open Project folders");
    });

    it("App passes both ways forward, except in the viewer window", () => {
      const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
      expect(appSource).toContain("onRescanAllFolders={shellViewer ? undefined : () => void rescanAllRoots()}");
      expect(appSource).toContain('onOpenProjectFolders={shellViewer ? undefined : () => showSettings("folders")}');
    });

    it("surfaces Save report failures inline in an alert instead of status-bar-only", () => {
      const html = render({ reportError: "Couldn't save the report: disk full." });
      expect(html).toContain('role="alert"');
      expect(html).toContain("Couldn&#x27;t save the report: disk full.");
    });
  });

  it("lists files elsewhere by their project, each cleaned from there", () => {
    // A delete never reaches outside the folder checked: each file elsewhere opens
    // Review & clean in its own project, with that file chosen.
    const cleaned: number[] = [];
    const withOrphans = { ...plan, orphanedFiles: [{ nodeId: 501, projectId: 9, path: "assets/logo.png", displayName: "logo.png", bytes: 1024 }] };
    const html = render({ operationPlan: withOrphans, projectNameFor: (id) => (id === 9 ? "Shared assets" : undefined), cleanElsewhere: (file) => cleaned.push(file.nodeId) });
    expect(html).toContain("In other projects: clean them there, listed below.");
    expect(html).toContain('<span class="orphaned-elsewhere-project">Shared assets</span>');
    expect(html).toContain("assets/logo.png");
    expect(html).toContain(">Clean in Shared assets</button>");
    expect(render()).toContain("Not moved here. Check them separately.");
  });

  it("offers to check just the folder open in Files, only for the project being checked", () => {
    // Cleaning up is mostly folders (old output, logs, builds); the whole project stays the default.
    const withFolder = render({ openFolder: { nodeId: 41, label: "old-output", projectId: 17 } });
    expect(withFolder).toContain(">This folder: old-output</button>");
    expect(withFolder).toMatch(/<button type="button" class="active" aria-pressed="true"[^>]*>Whole project<\/button>/);
    const checking = render({ openFolder: { nodeId: 41, label: "old-output", projectId: 17 }, planTargetNode: { nodeId: 41, label: "old-output", kind: "directory" } });
    expect(checking).toContain("This folder");
    expect(checking).toMatch(/aria-pressed="true"[^>]*>This folder: old-output<\/button>/);
    // Another project's folder, or none open: no folder choice.
    expect(render({ openFolder: { nodeId: 41, label: "old-output", projectId: 99 } })).not.toContain("This folder:");
    expect(render()).not.toContain("This folder:");
  });

  it("shows a move's message inside the move step whatever started it (the moment after a backup included)", () => {
    const message = "Move cancelled. Nothing changed.";
    // The second <li class="free-space-step …"> is step 2, Move to recovery folder….
    const moveStep = (html: string) => html.indexOf("<li class=\"free-space-step ", html.indexOf("<li class=\"free-space-step ") + 1);
    // App records the step inside runMutationMove, so the step buttons, the
    // moment and the palette all land here.
    const moved = render({ mutationMessage: message, lastMutationStep: "move" });
    expect(moveStep(moved)).toBeGreaterThan(0);
    expect(moved.indexOf(message)).toBeGreaterThan(moveStep(moved));
    const backedUp = render({ mutationMessage: message, lastMutationStep: "backup" });
    expect(backedUp.indexOf(message)).toBeGreaterThan(0);
    expect(backedUp.indexOf(message)).toBeLessThan(moveStep(backedUp));
  });

  it("shows back up, move and Recovery as visible steps, with no separate unlock", () => {
    const html = render();
    expect(html).toContain("Free up space: back up, then move");
    expect(html).toContain("Back up…");
    expect(html).toContain("Move to recovery folder…");
    // The old third step, "Later, in Recovery", is now a footer under both cards.
    expect(html).not.toContain("Later, in Recovery");
    expect(html).toContain("Moved files earlier? Restore them or delete them permanently in Recovery.");
    expect(html).not.toContain("Unlock");
    expect(html).not.toContain("holding");
    // The private-file line says the backup includes them, before anything is copied.
    expect(html).toContain("This backup will include 2 private or protected files");
    expect(withoutTerms(html)).toContain("Files to back up and move: 12 files");
    for (const tag of html.match(/<button\b[^>]*>/g) ?? []) {
      if (tag.includes("aria-expanded")) continue;
      expect(tag, tag).toMatch(/data-help="[^"]{20,}"/);
    }
  });

  it("never shows 0 B while the link check runs, and makes both actions wait with the reason", () => {
    const html = render({ operationPlan: { ...plan, relationshipEvidenceComplete: false, recoverableBytes: { owned: 0, orphanedOnRemoval: 0, total: 0, partial: true } } });
    expect(html).toContain("Not known yet");
    expect(html).not.toContain("0 B+");
    expect(html).toContain("Wait for the link check to finish, then press Check again.");
  });

  it("puts the result of a stopped move inside the move step, as a stop", () => {
    const html = render({ lastMutationMove: { operationId: 1, entries: [], spaceRecovered: 0, moved: 2, skipped: 0, failed: 0, removedDirs: 0, removedLinks: 0, cancelled: true, returnedToOrigin: 2, notReached: 3 } });
    expect(html).toContain("You stopped the move");
    expect(html).toContain("2 files are back in the project");
    expect(html).not.toContain("Moved 2 files to the recovery folder");
  });

  it("keeps a waiting Remove project visible, with what happens next and a way to cancel it", () => {
    const html = render({ pendingRemoval: { project, rootId: 9, fromApps: false, fromHangar: true }, onCancelRemoval: noop });
    expect(html).toContain("Removing Demo");
    expect(html).toContain("it&#x27;s also removed from Code Hangar");
    expect(html).toContain("Cancel removal");
  });

  it("shows the list removals left after the move, with Remove from lists", () => {
    const html = render({ removalResult: { project, rootId: 9, filesMoved: 12, apps: "not-asked", hangar: "waiting", waitingForUnsaved: true }, onFinishRemoval: noop, onDismissRemovalResult: noop });
    expect(html).toContain("Files moved to the recovery folder (12 files)");
    expect(html).toContain("Still in Code Hangar: it has unsaved changes");
    expect(html).toContain("Remove from lists");
  });
});

describe("Delete in Review & clean", () => {
  const ready = { planReady: true, backupId: null, busy: false, deleteOffered: true } as const;

  it("enables Delete… without a backup, and keeps Move behind one", () => {
    const state = safeManageActionState(ready);
    expect(state.deleteDisabled).toBe(false);
    expect(state.moveDisabled).toBe(true);
    expect(state.deleteHelp).toContain("You confirm the exact number of files first");
    expect(state.nextStep).toBe("Next: choose how to free up space.");
    // Without Delete… in this build the old chain stays word for word.
    expect(safeManageActionState({ planReady: true, backupId: null, busy: false }).nextStep).toBe("Next: back up these files.");
  });

  it("gives Delete… a reason for every way it waits", () => {
    const cases: [Parameters<typeof safeManageActionState>[0], string][] = [
      [{ ...ready, planReady: false }, "Run the cleanup check first."],
      [{ ...ready, linksComplete: false }, "Wait for the link check to finish."],
      [{ ...ready, partialScan: true }, "Some folders weren't fully scanned. Re-scan the project, then press Check again."],
      [{ ...ready, busy: true }, "Wait for the current action to finish."],
      [{ ...ready, recoveryPending: true }, "An earlier action didn't finish. Decide what to do first."],
      [{ ...ready, planStale: true }, "Files changed since the check. Press Check again first."],
      [{ ...ready, deletableFiles: 0 }, "Nothing here can be deleted: every item stays in the project."],
      [{ ...ready, deletableFiles: 0, nothingToDelete: "the true reason" }, "the true reason"]
    ];
    for (const [input, reason] of cases) {
      const state = safeManageActionState(input);
      expect(state.deleteDisabled, reason).toBe(true);
      expect(state.deleteHelp).toBe(reason);
    }
  });

  it("points the next step at Delete… and Back up… once nothing is flagged", () => {
    const none = { shared: 0, dependents: 0, sensitiveProtected: 0, gitWarnings: 0 };
    const next = cleanupNextStep({ linksComplete: true, partial: false, counts: none, backupReady: false, mutationAvailable: true, deleteOffered: true });
    expect(next.title).toBe("Nothing flagged. Next: choose how to free up space");
    expect(next.action).toBe("choose");
    expect(`${next.title} ${next.detail}`.toLowerCase()).not.toContain("safe to delete");
    expect(cleanupNextStep({ linksComplete: true, partial: false, counts: none, backupReady: false, mutationAvailable: true, deleteOffered: true, deleted: true }).action).toBe("recheck");
  });

  const noop = () => undefined;
  const plan = {
    planId: "preview-17-1", schema: "operation_plan/1", createdAt: "2026-09-24T12:00:00Z",
    target: { nodeId: 17, projectId: 17, kind: "project", path: "C:\\synthetic\\Demo", displayName: "Demo" },
    actionLabel: "Read-only local review", items: [],
    recoverableBytes: { owned: 4096, orphanedOnRemoval: 1024, total: 5120, partial: false },
    sharedAssets: [], danglingAfter: [], danglingTruncated: false, sensitiveFiles: [], protectedHits: [], gitWarnings: [],
    confidenceSummary: { high: 0, medium: 0, low: 0, unknown: 0 },
    recommendedAction: "Synthetic backend note.", readOnlyPreview: true, planStale: false, partialFootprint: false,
    relationshipEvidenceComplete: true, externalServicesUnaffected: true, targetFingerprint: "fingerprint-demo",
    mutationScope: { fileCount: 10, fileBytes: 4096, protectedFileCount: 2, protectedFileBytes: 64, retainedCount: 1, retainedPaths: ["shared.bin"] }
  } as OperationPlan;
  const project = { id: 17, name: "Demo", path: "C:\\synthetic\\Demo", source: "scan", contextCount: 1, pinned: false, scanState: "scanned" } as ProjectSummary;
  const props = {
    planTargetNode: null, setPlanTargetNode: noop, selectedProject: project, selectedProjectId: 17, preview: null,
    planJobId: null, planJobStatus: null, planLoading: false, operationPlan: plan, setOperationPlan: noop,
    riskReport: null, setRiskReport: noop, reportLoading: false, advancedMode: false, mutationAvailable: true,
    mutationBackupId: null, mutationBackupLevel: "standard" as const, setMutationBackupLevel: noop,
    mutationAllowSameVolume: false, mutationIncludeProtected: false, setMutationAllowSameVolume: noop,
    mutationBusy: false, mutationMessage: null, mutationProgress: null, cancelMutation: noop, lastMutationMove: null,
    setPlanJobId: noop, setPlanJobStatus: noop, setPlanLoading: noop, setStatusText: noop,
    buildPreviewPlan: noop, cancelPreviewPlan: noop, exportRiskReport: noop, runMutationBackup: noop, runMutationMove: noop,
    selectProject: noop, showDiscover: noop, showRecovery: noop, setOrphanScope: noop, setOrphanMode: noop, setOrphanAutoRunSeq: noop,
    onOpenDelete: noop
  };
  const render = (overrides: Partial<Parameters<typeof ReviewImpactView>[0]> = {}) =>
    renderToStaticMarkup(createElement(ReviewImpactView, { ...props, ...overrides }));

  it("explains why the Ready count is smaller than Files to back up and move", () => {
    // Private files stay unless ticked in Delete, and a backup and move can include them.
    const html = render({ mutationIncludeProtected: true });
    expect(withoutTerms(html)).toContain("Files to back up and move: 12 files");
    expect(html).toContain("Ready: 10 files (4.0 KB) can be deleted or moved.");
    expect(html).toContain("2 private or protected files stay unless you tick them in Delete. A backup and move can include them, so Files to back up and move can show 2 more files.");
    // The space estimate says how much more the private and protected files would free.
    expect(html).toContain("Plus 64 B in private and protected files, which you can tick in Delete.");
    expect(privateNeverDeletedLine(1)).toBe("1 private or protected file stays unless you tick it in Delete. A backup and move can include it, so Files to back up and move can show 1 more file.");
  });

  it("shows Delete and Move side by side, Delete first", () => {
    const html = render();
    expect(html).toContain("Free up space: delete or move");
    expect(html).toContain("Ready: 10 files (4.0 KB) can be deleted or moved. 3 items stay where they are.");
    expect(html).toContain("Delete from the project");
    expect(html).toContain("Choose how: with a backup, to the Recycle Bin, or permanently. Private files stay unless you tick them; shared files always stay.");
    expect(html).toContain("Takes the files out of the project into a folder you choose. You can restore them from Recovery.");
    const deleteButton = /<button[^>]*>Delete…<\/button>/.exec(html)?.[0] ?? "";
    expect(deleteButton).not.toContain("disabled");
    expect(html.indexOf("Delete from the project")).toBeLessThan(html.indexOf("Move to recovery folder…"));
    expect(html).toContain("Moved files earlier? Restore them or delete them permanently in Recovery.");
    for (const tag of html.match(/<button\b[^>]*>/g) ?? []) {
      if (tag.includes("aria-expanded")) continue;
      expect(tag, tag).toMatch(/data-help="[^"]{20,}"/);
    }
  });

  it("disables Delete… with its reason while an earlier action is unsettled", () => {
    const html = render({ recoveryPending: true });
    const deleteButton = /<button[^>]*>Delete…<\/button>/.exec(html)?.[0] ?? "";
    expect(deleteButton).toContain("disabled");
    expect(html).toContain("An earlier action didn&#x27;t finish. Decide what to do first.");
  });

  it("shows a delete's result card with its buttons, and asks for Check again after it", () => {
    const html = render({
      lastReviewDelete: {
        summary: { operationId: 5, mode: "backupThenDelete", doneFiles: 10, doneBytes: 4096, kept: [], failed: [], stopped: false, outcomeUnknown: false, folderEmpty: false, freedByDrive: [{ drive: "C:", freedBytes: 4096 }], backup: { id: 31, folder: "D:\\Backups\\Demo" } },
        context: { targetName: "Demo", reviewedFiles: 10 }
      },
      onOpenBackupFolder: noop
    });
    expect(html).toContain("Deleted 10 files from Demo.");
    expect(html).toContain("Your backup is in D:\\Backups\\Demo, every copy checked.");
    expect(html).toContain("Open backup folder");
    expect(html).toContain("Files changed since the check. Press Check again first.");
    expect(html).toContain("Done: the files are deleted");
  });

  // Live QA of 25 Sep 2026. The scopes below are the exact JSON the backend sends for a real
  // scan (pinned in crates/hangar-api/src/delete_flow_scan_tests.rs): node_modules is kept as
  // one item, so the check has no file to delete, and the screen said "every item is private or
  // shared" with 0 private and 0 shared.
  const scannedNodeModules = {
    fileCount: 0, fileBytes: 0, protectedFileCount: 0, protectedFileBytes: 0,
    retainedCount: 1, retainedPaths: ["node_modules"],
    unlistedFolderCount: 1, unlistedFolderPaths: ["node_modules"], linkCount: 0
  };

  // Product contract: everything can be deleted when it's clearly marked and warned, so
  // Delete… opens and the dialog offers node_modules with its own tick.
  it("opens Delete… on a scanned node_modules, which the dialog can include, never saying private or shared", () => {
    const html = render({
      operationPlan: { ...plan, target: { ...plan.target, kind: "directory", displayName: "node_modules", path: "C:\\synthetic\\Demo\\node_modules" }, mutationScope: scannedNodeModules }
    });
    const deleteButton = /<button[^>]*>Delete…<\/button>/.exec(html)?.[0] ?? "";
    expect(deleteButton).not.toContain("disabled");
    expect(html).toContain("Ready: no file is listed yet. You can include the folders kept as one item when you delete.");
    expect(html).not.toMatch(/private or shared/);
    expect(html).toContain("1 folder kept as one item stays where it is and won&#x27;t be backed up or moved.");
    expect(html).toContain("node_modules is kept as one item: Code Hangar doesn&#x27;t list the files inside it, so nothing in it is backed up or moved. You can include it when you delete.");
    // A .ssh folder is never included, so on its own it never opens Delete….
    const keys = render({
      operationPlan: { ...plan, mutationScope: { ...scannedNodeModules, retainedPaths: [".ssh"], unlistedFolderPaths: [".ssh"] } }
    });
    const keysButton = /<button[^>]*>Delete…<\/button>/.exec(keys)?.[0] ?? "";
    expect(keysButton).toContain("disabled");
    expect(keysButton).toContain("Nothing here can be deleted. .ssh is kept as one item");
    expect(html).not.toContain("shared or excluded item");
  });

  it("enables Delete… for a scanned project whose link sits in a listed folder", () => {
    // The whole project with lib\self pointing back to it: 3 files, 1 link that stays.
    const html = render({
      operationPlan: { ...plan, mutationScope: { fileCount: 3, fileBytes: 60, protectedFileCount: 0, protectedFileBytes: 0, retainedCount: 1, retainedPaths: ["lib/self"], unlistedFolderCount: 0, unlistedFolderPaths: [], linkCount: 1 } }
    });
    const deleteButton = /<button[^>]*>Delete…<\/button>/.exec(html)?.[0] ?? "";
    expect(deleteButton).not.toContain("disabled");
    expect(html).toContain("1 link stays where it is and won&#x27;t be backed up or moved.");
  });

  it("keeps the old chain when this build doesn't offer Delete…", () => {
    const html = render({ onOpenDelete: undefined });
    expect(html).toContain("Free up space: back up, then move");
    expect(html).not.toContain("Delete from the project");
  });

  it("waits for all files to be deleted before a pending Remove project leaves the lists", () => {
    const html = render({ pendingRemoval: { project, rootId: 9, fromApps: false, fromHangar: true, filesAction: "delete" }, onCancelRemoval: noop });
    expect(html).toContain("After all its files are deleted and its folder is empty, it&#x27;s also removed from Code Hangar. If the delete stops early or leaves items behind, it stays listed.");
  });
});

// Live walk of 27 Nov 2026 on a real catalogue: Run cleanup check was refused because
// another project folder wasn't scanned yet. The page kept saying "Not checked yet" and
// the reason was only in the status bar, cut after a few words.
describe("a cleanup check that didn't run says why on the page", () => {
  const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

  it("shows the reason in place of 'Not checked yet', as an alert, and the badge says it couldn't check", () => {
    expect(reviewImpactSource).toContain("const checkFailure = !planLoading && !operationPlan ? planFailure : null;");
    expect(reviewImpactSource).toContain('<p className="scan-error result-empty" role="alert">{checkFailure}</p>');
    expect(reviewImpactSource).toMatch(/: checkFailure\s*\? "Couldn’t check"\s*: "Not checked yet";/);
  });

  it("every way the check can fail sets the reason, and a new check or another target clears it", () => {
    for (const action of ["run the cleanup check", "finish the cleanup check", "keep track of the cleanup check"]) {
      expect(appSource, action).toContain(`setPlanFailure(backendErrorParagraph(`);
      expect(appSource.split(`"${action}"`).length - 1, action).toBeGreaterThanOrEqual(2);
    }
    expect(appSource.match(/setPlanFailure\(backendErrorParagraph\(/g)).toHaveLength(3);
    expect(appSource).toMatch(/setPlanLoading\(true\);\s*setPlanFailure\(null\);/);
    expect(appSource).toMatch(/useEffect\(\(\) => \{\s*setPlanFailure\(null\);\s*\}, \[planTargetNode\?\.nodeId, selectedProjectId\]\);/);
    expect(appSource).toContain("planFailure={planFailure}");
  });
});

// Live walk of 28 Nov 2026: the screen said "Make changes and ask to delete" and the
// Windows question said "Queue a checked cleanup for review" for the same permission.
describe("the Windows question names each permission as the screen does", () => {
  it("every permission label in Settings is the label the native question uses", () => {
    const settings = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8") as string;
    const native = readFileSync(new URL("../../src-tauri/src/native_destructive_confirmation.rs", import.meta.url), "utf8") as string;
    const options = [...settings.matchAll(/\{ id: "([a-z_]+)", label: "([^"]+)", help: /g)].map((match) => [match[1], match[2]] as const);
    expect(options.length).toBe(8);
    const labelFn = native.slice(native.indexOf("fn automation_scope_label"), native.indexOf("other => other"));
    for (const [id, label] of options) {
      expect(labelFn, id).toContain(`"${id}" => "${label}",`);
    }
  });
});
