// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { beginFileWrite, editsPaused, fileNameForWrite, hasPendingFileWrites, pendingFileWrites, pendingFileWritesSummary, setEditCloseReady, setEditClosing, subscribeEditLifecycle } from "../editLifecycle";

const releases: Array<() => void> = [];
function begin(label = "Saving notes.md") {
  const release = beginFileWrite(label);
  releases.push(release);
  return release;
}
beforeEach(() => setEditCloseReady(true));
afterEach(() => {
  releases.splice(0).forEach((release) => release());
  setEditClosing(false);
  setEditCloseReady(false);
  expect(hasPendingFileWrites()).toBe(false);
});

describe("native close and file-write lifecycle", () => {
  it("blocks every new write before close readiness without losing an active lease", () => {
    const release = begin();
    setEditCloseReady(false);
    expect(() => beginFileWrite("Saving notes.md")).toThrow("waiting for window-close protection");
    expect(hasPendingFileWrites()).toBe(true);
    release();
    expect(hasPendingFileWrites()).toBe(false);
    setEditClosing(false);
    expect(() => beginFileWrite("Saving notes.md")).toThrow("waiting for window-close protection");
    setEditCloseReady(true);
    begin()();
  });

  it("notifies lifecycle subscribers only on changes and releases idempotently", () => {
    const observe = vi.fn();
    const unsubscribe = subscribeEditLifecycle(observe);
    try {
      setEditCloseReady(true);
      setEditClosing(false);
      expect(observe).not.toHaveBeenCalled();
      const release = begin();
      expect(observe).toHaveBeenCalledTimes(1);
      release();
      release();
      expect(observe).toHaveBeenCalledTimes(2);
      setEditClosing(true);
      setEditClosing(true);
      setEditCloseReady(false);
      setEditCloseReady(false);
      expect(observe).toHaveBeenCalledTimes(4);
    } finally {
      unsubscribe();
    }
    setEditClosing(false);
    setEditCloseReady(true);
    expect(observe).toHaveBeenCalledTimes(4);
  });

  it("keeps close blocked until every overlapping write finishes", () => {
    expect(hasPendingFileWrites()).toBe(false);
    const first = begin();
    const second = begin();
    expect(hasPendingFileWrites()).toBe(true);
    first();
    expect(hasPendingFileWrites()).toBe(true);
    second();
    expect(hasPendingFileWrites()).toBe(false);
  });

  it("releases idempotently without consuming another writer's lease", () => {
    const first = begin();
    const second = begin();
    first();
    first();
    expect(hasPendingFileWrites()).toBe(true);
    second();
    second();
    expect(hasPendingFileWrites()).toBe(false);
    const next = begin();
    expect(hasPendingFileWrites()).toBe(true);
    next();
  });

  it("rejects a new write during close confirmation without altering active writes", () => {
    const release = begin();
    setEditClosing(true);
    expect(editsPaused()).toBe(true);
    expect(() => beginFileWrite("Saving notes.md")).toThrow("Finish the close confirmation");
    expect(hasPendingFileWrites()).toBe(true);
    release();
    expect(hasPendingFileWrites()).toBe(false);
    expect(() => beginFileWrite("Saving notes.md")).toThrow("Finish the close confirmation");
    expect(hasPendingFileWrites()).toBe(false);
  });

  it("permits writes again after a denied or cancelled close", () => {
    setEditClosing(true);
    setEditClosing(false);
    expect(editsPaused()).toBe(false);
    const release = begin();
    expect(hasPendingFileWrites()).toBe(true);
    release();
  });

  it("retains a write through async reconciliation and releases even after failure", async () => {
    let reconcile: (() => void) | undefined;
    const waitForReconciliation = new Promise<void>((resolve) => { reconcile = resolve; });
    const write = async () => {
      const release = begin();
      try {
        await Promise.resolve();
        await waitForReconciliation;
        throw new Error("refresh failed after apply");
      } finally {
        release();
      }
    };
    const result = write().catch((cause: unknown) => cause);
    await Promise.resolve();
    expect(hasPendingFileWrites()).toBe(true);
    reconcile?.();
    expect(await result).toEqual(new Error("refresh failed after apply"));
    expect(hasPendingFileWrites()).toBe(false);
  });

  it("wires every Values/history/check write through try/finally without wrapping static reads", () => {
    const cases = [
      ["ValueEditor", "applyPending", "api.applyValueEdit"],
      ["PreviousVersions", "restore", "api.editSnapshotRestore"],
      ["PreviousVersions", "undoSession", "onUndoAiSession(nodeId, sessionId)"],
      ["CorrectionChecks", "approve", "api.projectCheckApprove"],
      ["CorrectionChecks", "revoke", "api.projectCheckRevoke"],
      ["CorrectionChecks", "runProjectCheck", "api.projectCheckRun"],
      ["CorrectionChecks", "rollbackCorrection", "api.editSnapshotRestore"]
    ];
    for (const [file, handler, command] of cases) {
      const source = readFileSync(new URL(`../views/project-center/${file}.tsx`, import.meta.url), "utf8") as string;
      const body = source.split(`async function ${handler}(`)[1]?.split("\n  async function ")[0] ?? "";
      const acquire = body.indexOf("releaseWrite = beginFileWrite(");
      expect(acquire, `${file}.${handler} starts a lease`).toBeGreaterThan(body.indexOf("try {"));
      expect(acquire, `${file}.${handler} guards the command`).toBeLessThan(body.indexOf(command));
      expect(body, `${file}.${handler} always releases`).toMatch(/finally\s*\{\s*releaseWrite\?\.\(\)/);
    }
    const checks = readFileSync(new URL("../views/project-center/CorrectionChecks.tsx", import.meta.url), "utf8") as string;
    const staticCheck = checks.split("async function runStatic(")[1]?.split("async function approve(")[0];
    expect(staticCheck).not.toContain("beginFileWrite");
  });
});

describe("named file writes", () => {
  it("records every write by its label and start time, oldest first", () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(1_000);
      const notes = begin("Saving notes.md");
      vi.setSystemTime(2_500);
      const readme = begin("Putting back an earlier version of README.md");
      expect(pendingFileWrites()).toEqual([
        { label: "Saving notes.md", startedAt: 1_000 },
        { label: "Putting back an earlier version of README.md", startedAt: 2_500 }
      ]);
      expect(pendingFileWritesSummary()).toBe("saving notes.md; putting back an earlier version of README.md");
      notes();
      expect(pendingFileWrites().map((write) => write.label)).toEqual(["Putting back an earlier version of README.md"]);
      readme();
      expect(pendingFileWrites()).toEqual([]);
      expect(pendingFileWritesSummary()).toBe("");
    } finally {
      vi.useRealTimers();
    }
  });

  it("releases only its own entry, idempotently, even when two writes share a label", () => {
    const first = begin("Saving notes.md");
    const second = begin("Saving notes.md");
    first();
    first();
    expect(pendingFileWrites()).toHaveLength(1);
    second();
    second();
    expect(pendingFileWrites()).toHaveLength(0);
  });

  it("never hands out its own record and never stores an empty label", () => {
    const release = begin("   ");
    const [write] = pendingFileWrites();
    expect(write.label).toBe("Saving a file");
    write.label = "changed";
    expect(pendingFileWrites()[0].label).toBe("Saving a file");
    release();
  });

  it("names a file from its path, with a fallback when the path is unknown", () => {
    expect(fileNameForWrite("C:\\Projects\\Alpha\\notes.md")).toBe("notes.md");
    expect(fileNameForWrite("/home/me/README.md")).toBe("README.md");
    expect(fileNameForWrite(undefined)).toBe("this file");
    expect(fileNameForWrite("")).toBe("this file");
  });
});
