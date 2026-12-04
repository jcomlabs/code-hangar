// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createAsyncViewScope } from "../asyncViewScope";
import { beginFileWrite, hasPendingFileWrites, setEditCloseReady } from "../editLifecycle";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

afterEach(() => { setEditCloseReady(false); expect(hasPendingFileWrites()).toBe(false); });

describe("file-scoped async view lifetime", () => {
  it("cannot begin before mount or after unmount and invalidates even StrictMode's same-instance remount", () => {
    const scope = createAsyncViewScope();
    expect(scope.begin("load")).toBeNull();
    const cleanup = scope.activate();
    const first = scope.begin("load")!;
    expect(first.current()).toBe(true);
    cleanup();
    expect(first.current()).toBe(false);
    expect(scope.begin("action", true)).toBeNull();
    const finalCleanup = scope.activate();
    const second = scope.begin("load")!;
    cleanup(); // A stale cleanup may not retire the newer activation.
    expect(first.current()).toBe(false);
    expect(second.current()).toBe(true);
    finalCleanup();
    expect(second.current()).toBe(false);
  });

  it("keeps only the newest history/detection response and never lets an old finally clear its loading state", async () => {
    const scope = createAsyncViewScope();
    scope.activate();
    const oldResponse = deferred<string>();
    const newResponse = deferred<string>();
    let painted = "";
    let loading = false;
    const load = async (response: Promise<string>) => {
      const request = scope.begin("load")!;
      loading = true;
      try {
        const value = await response;
        if (request.current()) painted = value;
      } finally {
        if (request.current()) loading = false;
        request.finish();
      }
    };
    const oldLoad = load(oldResponse.promise);
    const newLoad = load(newResponse.promise);
    oldResponse.resolve("obsolete file A history");
    await oldLoad;
    expect(painted).toBe("");
    expect(loading).toBe(true);
    newResponse.resolve("current file history");
    await newLoad;
    expect(painted).toBe("current file history");
    expect(loading).toBe(false);
  });

  it("serializes actions synchronously but permits their read-only refresh to complete independently", () => {
    const scope = createAsyncViewScope();
    scope.activate();
    const action = scope.begin("action", true)!;
    expect(scope.begin("action", true)).toBeNull(); // Double click before React commits disabled.
    const refresh = scope.begin("load")!;
    expect(action.current()).toBe(true);
    refresh.finish();
    expect(action.current()).toBe(true);
    action.finish();
    const next = scope.begin("action", true)!;
    action.finish();
    expect(next.current()).toBe(true);
  });

  it.each(["success", "failure"] as const)("suppresses late %s/rollback UI after navigation while always releasing the native write lease", async (outcome) => {
    setEditCloseReady(true);
    const scope = createAsyncViewScope();
    const unmount = scope.activate();
    const response = deferred<{ rollbackSnapshotId: number }>();
    const publish = vi.fn();
    const error = vi.fn();
    const clearBusy = vi.fn();
    const refreshFile = vi.fn();
    const request = scope.begin("action", true)!;
    const operation = async () => {
      const release = beginFileWrite("Saving notes.md");
      try {
        const result = await response.promise;
        if (!request.current()) return;
        publish(result);
        refreshFile(11);
      } catch (cause) {
        if (request.current()) error(cause);
      } finally {
        release();
        if (request.current()) clearBusy();
        request.finish();
      }
    };
    const pending = operation();
    expect(hasPendingFileWrites()).toBe(true);
    unmount();
    scope.activate();
    const newFileAction = scope.begin("action", true)!;
    if (outcome === "success") response.resolve({ rollbackSnapshotId: 901 });
    else response.reject(new Error("old file failed"));
    await pending;
    expect(publish).not.toHaveBeenCalled();
    expect(error).not.toHaveBeenCalled();
    expect(refreshFile).not.toHaveBeenCalled();
    expect(clearBusy).not.toHaveBeenCalled();
    expect(newFileAction.current()).toBe(true);
    expect(hasPendingFileWrites()).toBe(false);
  });

  it("invalidates an operation that navigates away during its reconciliation too", async () => {
    const scope = createAsyncViewScope();
    const unmount = scope.activate();
    const request = scope.begin("action", true)!;
    const reconciliation = deferred<void>();
    const afterRefresh = vi.fn();
    const pending = (async () => {
      await reconciliation.promise;
      if (request.current()) afterRefresh();
      request.finish();
    })();
    unmount();
    reconciliation.resolve();
    await pending;
    expect(afterRefresh).not.toHaveBeenCalled();
  });

  it("wires immediate keyed scope changes and guards every component response, catch and finally", () => {
    const history = readFileSync(new URL("../views/project-center/PreviousVersions.tsx", import.meta.url), "utf8") as string;
    const checks = readFileSync(new URL("../views/project-center/CorrectionChecks.tsx", import.meta.url), "utf8") as string;
    expect(history).toContain("<PreviousVersionsForFile key={props.nodeId}");
    expect(checks).toContain("<CorrectionChecksForFile key={`${props.projectId}:${props.nodeId}`}");
    for (const source of [history, checks]) expect(source).toContain("useLayoutEffect(() => scope.activate(), [scope])");
    const handlers = [[history, ["restore", "undoSession", "compare"]], [checks, ["runStatic", "approve", "revoke", "runProjectCheck", "rollbackCorrection"]]] as const;
    for (const [source, names] of handlers) for (const name of names) {
      const body = source.split(`async function ${name}(`)[1]?.split("\n  async function ")[0] ?? "";
      expect(body, name).toContain('scope.begin("action", true)');
      expect(body, name).toMatch(/catch \((?:error|cause)\) \{\s*if \(!request.current\(\)\) return;/);
      expect(body, name).toContain("if (request.current()) set");
      expect(body, name).toContain("request.finish()");
    }
    expect(history).toContain("comparison.result.nodeId !== nodeId");
    expect(history).toContain("await onFileMutated(result.nodeId)");
    expect(checks).toContain("runResult.nodeId !== nodeId || runResult.projectId !== projectId");
    expect(checks).toContain("await onFileMutated(restored.nodeId)");
  });
});
