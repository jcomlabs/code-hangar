import { describe, expect, it } from "vitest";

import { canFinishProjectRemovalAfterDelete, removalResultNeedsFinish, removeProjectActionLabel } from "../removalChoiceWords";
import { canFinishProjectRemoval, projectRemovalAppNames, projectRemovalExecution, supportedRemovalAppNames, type PendingProjectRemoval } from "../removeProjectDialog";
import type { OperationPlan, ProjectSummary } from "../types";

describe("remove project action label", () => {
  it("names metadata removals instead of using an ambiguous generic command", () => {
    expect(removeProjectActionLabel({ fromApps: true, fromHangar: true, fromDisk: false })).toBe("Remove from apps & Code Hangar");
    expect(removeProjectActionLabel({ fromApps: true, fromHangar: false, fromDisk: false })).toBe("Remove from AI apps");
    expect(removeProjectActionLabel({ fromApps: false, fromHangar: true, fromDisk: false })).toBe("Remove from Code Hangar");
  });

  it("keeps disk removal behind Safe Manage", () => {
    expect(removeProjectActionLabel({ fromApps: false, fromHangar: false, fromDisk: true })).toBe("Continue to Review & clean");
    expect(removeProjectActionLabel({ fromApps: false, fromHangar: false, fromDisk: false })).toBe("Choose what to remove");
  });
});

describe("integrated project removal ordering", () => {
  const project: ProjectSummary = {
    id: 17, name: "Demo", path: "C:\\Projects\\Demo", source: "scan", contextCount: 1,
    pinned: false, scanState: "scanned", app: "cursor", apps: ["cursor", "cline"]
  };
  const pending: PendingProjectRemoval = { project, rootId: 9, fromApps: true, fromHangar: true };
  const target = { nodeId: 17, kind: "project" } as OperationPlan["target"];

  it("performs no listing removal when handing off to disk review", () => {
    for (const fromApps of [false, true]) {
      for (const fromHangar of [false, true]) {
        expect(projectRemovalExecution({ fromApps, fromHangar, fromDisk: true })).toEqual({
          removeAppsNow: false,
          removeHangarNow: false,
          reviewDisk: true,
          deferMetadata: fromApps || fromHangar
        });
      }
    }
  });

  it("keeps independently selected listing removal immediate when no disk review is requested", () => {
    expect(projectRemovalExecution({ fromApps: true, fromHangar: true, fromDisk: false })).toEqual({
      removeAppsNow: true, removeHangarNow: true, reviewDisk: false, deferMetadata: false
    });
  });

  it("finishes deferred listing removal only for the same successfully moved whole project", () => {
    const success = { moved: 4, skipped: 0, failed: 0 };
    expect(canFinishProjectRemoval(pending, target, success)).toBe(true);
    expect(canFinishProjectRemoval(null, target, success)).toBe(false);
    expect(canFinishProjectRemoval(pending, { ...target, nodeId: 18 }, success)).toBe(false);
    expect(canFinishProjectRemoval(pending, { ...target, kind: "file" }, success)).toBe(false);
    expect(canFinishProjectRemoval(pending, target, { ...success, skipped: 1 })).toBe(false);
    expect(canFinishProjectRemoval(pending, target, { ...success, failed: 1 })).toBe(false);
    expect(canFinishProjectRemoval(pending, target, { ...success, moved: 0 })).toBe(false);
    expect(canFinishProjectRemoval(pending, target, { ...success, retainedContent: true })).toBe(false);
    expect(canFinishProjectRemoval(pending, target, { ...success, cancelled: true })).toBe(false);
  });

  it("does not advertise a reversible registration removal just because an app was detected", () => {
    expect(projectRemovalAppNames(project)).toEqual(["Cursor"]);
    // Detection is still broader than removal: these are found but cannot be
    // reversibly un-registered, so the dialog must not offer to do it.
    expect(projectRemovalAppNames({ app: "cline", apps: ["vscode", "omp", "openclaw"] })).toEqual([]);
    expect(projectRemovalAppNames({ app: "codex", apps: ["chatgpt", "claude", "claude_code", "hermes", "antigravity"] })).toEqual([
      "ChatGPT / Codex", "Claude Code", "Hermes", "Antigravity"
    ]);
  });

  it("offers OpenCode, now that its registration can be removed and put back", () => {
    // This used to sit in the unsupported list above. OpenCode's project,
    // directory and session rows are now taken and restored as a unit, so
    // leaving it out would under-report what "remove everywhere" will do.
    expect(projectRemovalAppNames({ app: "opencode", apps: [] })).toEqual(["OpenCode"]);
    expect(projectRemovalAppNames({ app: "cursor", apps: ["opencode"] })).toEqual(["Cursor", "OpenCode"]);
  });

  it("names every supported app in the 'not in any app' message from the same table", () => {
    // The status used to list a hand-written set that had drifted (no OpenCode).
    expect(supportedRemovalAppNames()).toBe("Antigravity, Cursor, ChatGPT / Codex, Claude Code, Hermes, OpenCode");
  });

  it("after a Review & clean delete, finishes the removal only when the folder ended up empty and nothing stopped, failed or is unknown", () => {
    const done = { folderEmpty: true, stopped: false, outcomeUnknown: false, failed: [], putBack: null };
    expect(canFinishProjectRemovalAfterDelete(done)).toBe(true);
    expect(canFinishProjectRemovalAfterDelete({ ...done, folderEmpty: false })).toBe(false);
    expect(canFinishProjectRemovalAfterDelete({ ...done, stopped: true })).toBe(false);
    expect(canFinishProjectRemovalAfterDelete({ ...done, outcomeUnknown: true })).toBe(false);
    expect(canFinishProjectRemovalAfterDelete({ ...done, failed: [{ reason: "inUse", count: 1, examples: ["app.log"] }] })).toBe(false);
    // Windows deleted an item outright and Code Hangar put its files back: stopped is false, but the files are back.
    expect(canFinishProjectRemovalAfterDelete({ ...done, putBack: { item: "build", count: 3 } })).toBe(false);
  });

  it("offers Remove from lists only while a list removal the person asked for is still waiting", () => {
    expect(removalResultNeedsFinish({ apps: "done", hangar: "done" })).toBe(false);
    expect(removalResultNeedsFinish({ apps: "not-asked", hangar: "not-asked" })).toBe(false);
    expect(removalResultNeedsFinish({ apps: "done", hangar: "waiting" })).toBe(true);
    expect(removalResultNeedsFinish({ apps: "failed", hangar: "not-asked" })).toBe(true);
    expect(removalResultNeedsFinish({ apps: "done", hangar: "failed" })).toBe(true);
  });
});
