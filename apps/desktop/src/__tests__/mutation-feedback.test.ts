// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { refreshCompletedMutationViews } from "../mutationFeedback";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
const backup = app.slice(app.indexOf("const runMutationBackup = useCallback"), app.indexOf("const removeProjectFromApps = useCallback"));
const appRemoval = app.slice(app.indexOf("const removeProjectFromApps = useCallback"), app.indexOf("const runMutationMove = useCallback"));
const move = app.slice(app.indexOf("const runMutationMove = useCallback"), app.indexOf("const runMutationRestore = useCallback"));
const handoff = app.slice(app.indexOf("const confirmRemoveProject = useCallback"), app.indexOf("const undoAppRemoval = useCallback"));

describe("completed mutation feedback", () => {
  it("keeps independent recovery refreshes running and returns failures as warnings", async () => {
    const calls: string[] = [];
    const warnings = await refreshCompletedMutationViews([
      { label: "History", run: async () => { calls.push("history"); throw new Error("database busy"); } },
      { label: "Sidebar", run: async () => { calls.push("sidebar"); } },
      { label: "Projects", run: async () => { calls.push("projects"); } }
    ]);
    expect(calls).toEqual(["history", "sidebar", "projects"]);
    expect(warnings).toEqual(["History: database busy"]);
  });

  it("also contains a synchronous refresh failure without throwing away completed action state", async () => {
    expect(await refreshCompletedMutationViews([
      { label: "History", run: () => { throw new Error("unavailable"); } }
    ])).toEqual(["History: unavailable"]);
  });

  it("returns no warning when all refreshed views are current", async () => {
    expect(await refreshCompletedMutationViews([{ label: "History", run: async () => undefined }])).toEqual([]);
  });
});

describe("App mutation handoff contracts", () => {
  it("asks for one fresh one-use permission per action, after the picker and right before dispatch", () => {
    // Product contract: no separate unlock click. Back up… and Move to
    // recovery folder… each issue their own token, so a closed picker or a
    // cancelled confirmation spends nothing and every dispatch has its own token.
    expect(app).not.toContain("const enterMutationMode");
    for (const [source, command] of [[backup, "api.mutationBackupStart("], [move, "api.mutationMoveStart("]]) {
      const issue = source.indexOf('api.mutationTokenIssue("enter_mutation_mode")');
      expect(issue, "the action no longer asks for its own permission").toBeGreaterThan(-1);
      expect(source.split('api.mutationTokenIssue("enter_mutation_mode")')).toHaveLength(2);
      expect(issue).toBeGreaterThan(source.indexOf("if (!destination)"));
      expect(issue).toBeLessThan(source.indexOf(command));
      expect(source.slice(source.indexOf(command))).toContain("token)");
    }
    const confirm = move.indexOf("await requestConfirm(");
    expect(confirm, "the move no longer asks for confirmation").toBeGreaterThan(-1);
    expect(move.indexOf('api.mutationTokenIssue("enter_mutation_mode")')).toBeGreaterThan(confirm);
  });

  it("resets a same-project file review before opening whole-project removal", () => {
    const disk = handoff.slice(handoff.indexOf("if (execution.reviewDisk)"));
    // setMutationModeToken(null) left this list with the unlock state itself:
    // each action now asks for its own token, so there is none to reset.
    for (const reset of ["setPlanTargetNode(null)", "setOperationPlan(null)", "setRiskReport(null)", "setMutationBackupId(null)", "setLastMutationMove(null)"]) {
      expect(disk.indexOf(reset)).toBeGreaterThan(disk.indexOf("selectProject(project.id)"));
      expect(disk.indexOf(reset)).toBeLessThan(disk.indexOf("showReview()"));
    }
  });

  it("finishes selected metadata removal before fallible visual refresh and snapshots the confirmed intent", () => {
    expect(move.indexOf("const pendingRemoval = pendingPostMoveUnregister.current")).toBeLessThan(move.indexOf("api.mutationMoveStart("));
    expect(move.indexOf("api.rootsUnregister(")).toBeLessThan(move.indexOf("refreshCompletedMutationViews("));
    expect(move).not.toContain("await Promise.all([refreshMutationActivity(), refreshSideData()])");
    expect(move).toContain("The move itself is recorded and unchanged");
  });

  /// Pressing "Verified backup…" from a review opened through the sidebar did
  /// nothing at all — no copy, no error, no message. The button was enabled
  /// because a plan was loaded; the handler returned because the review scope
  /// is only held while the review route itself is open. Both guards were
  /// right, and both were silent, which is the one thing a disk action must
  /// never be: an enabled control that refuses without saying so is
  /// indistinguishable from a broken app.
  it("never lets a backup precondition refuse in silence", () => {
    const prologue = backup.slice(0, backup.indexOf("try {"));
    // "!mutationModeToken" is no longer a precondition: the permission is asked
    // for inside the action, and its failure is reported (see the harness tests).
    for (const guard of ["!activeOperationPlan", "mutationBusy", "!reviewScope"]) {
      const at = prologue.indexOf(guard);
      expect(at, `the ${guard} guard is gone`).toBeGreaterThan(-1);
      const untilReturn = prologue.slice(at, prologue.indexOf("return;", at));
      expect(untilReturn, `${guard} returns without telling anyone`).toContain("setMutationMessage(");
    }
  });

  it("never lets a move precondition refuse in silence", () => {
    const prologue = move.slice(0, move.indexOf("api.mutationMoveStart("));
    // "mutationBusy" is checked by the handler itself, not only by the disabled
    // button: the moment after a backup starts a move too.
    for (const guard of ["!activeOperationPlan", "mutationBusy", "mutationBackupId == null"]) {
      const at = prologue.indexOf(guard);
      expect(at, `the ${guard} guard is gone`).toBeGreaterThan(-1);
      const untilReturn = prologue.slice(at, prologue.indexOf("return;", at));
      expect(untilReturn, `${guard} returns without telling anyone`).toContain("setMutationMessage(");
    }
    // One bare return is legitimate: the drafts guard sets its own status text
    // and opens the Drafts panel before it returns true, so the caller staying
    // quiet is not silence.
    expect(move).toContain("blockCatalogRemovalForDrafts");
  });

  it("keeps a waiting Remove project when the person leaves Review & clean, and says so instead of dropping it", () => {
    expect(app).not.toContain('if (primaryView !== "review") pendingPostMoveUnregister.current = null;');
    const at = app.indexOf("const previousPrimaryViewRef");
    expect(at, "the leave-Review notice is gone").toBeGreaterThan(-1);
    const effect = app.slice(at, app.indexOf("}, [primaryView, showMoment]);", at));
    expect(effect).toContain("is on hold");
    expect(effect).not.toContain("pendingPostMoveUnregister.current = null");
    // Cancel removal is the only way the person drops it by hand.
    expect(app).toContain("onCancelRemoval={() => {");
  });

  it("treats app-list refresh failure as a warning after confirmed registration removal", () => {
    expect(appRemoval).toContain("const refreshWarnings = await refreshCompletedMutationViews(");
    const warning = appRemoval.slice(appRemoval.indexOf("if (canReport() && refreshWarnings.length > 0)"), appRemoval.indexOf("} catch (error)"));
    expect(warning).toContain("return true");
    expect(warning).not.toContain("return false");
  });
});
