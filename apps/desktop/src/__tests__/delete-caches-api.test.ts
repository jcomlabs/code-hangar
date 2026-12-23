import { afterEach, describe, expect, it, vi } from "vitest";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import { api } from "../api";
import type { OperationPlan, UnlistedInclude } from "../types";

// Review & clean › Delete, the shared caches' own tick : the tick has to reach the backend with the check and with the
// delete's own backup, even when it is the only one ticked. Without it the
// backend never lists the cache, so the tick would look dead.

afterEach(() => {
  invokeMock.mockReset();
  vi.unstubAllGlobals();
});

const plan = {
  planId: "preview-17-1",
  target: { nodeId: 17, kind: "project", displayName: "Payments API", path: "C:\\Projects\\Payments API" }
} as unknown as OperationPlan;

const NOTHING_TICKED: UnlistedInclude = { rebuildable: false, git: false, caches: false };
const CACHES_ONLY: UnlistedInclude = { rebuildable: false, git: false, caches: true };

describe("the caches tick reaches the backend", () => {
  it("carries a caches-only tick into the delete check", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    invokeMock.mockResolvedValue({});

    await api.mutationDeleteCheck(plan, "noBackup", null, false, CACHES_ONLY);

    expect(invokeMock).toHaveBeenCalledWith("mutation_delete_check", {
      request: {
        plan,
        mode: "noBackup",
        backupId: null,
        unlisted: CACHES_ONLY
      }
    });
  });

  it("carries it into the backup of Back up, then delete", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    invokeMock.mockResolvedValue({});

    await api.mutationBackupStart(plan, "D:\\Backups", "standard", false, false, "t", "delete", CACHES_ONLY);

    expect(invokeMock).toHaveBeenCalledWith("mutation_backup_start", {
      plan,
      destinationRoot: "D:\\Backups",
      level: "standard",
      allowSameVolume: false,
      includeProtected: false,
      token: "t",
      purpose: "delete",
      unlisted: CACHES_ONLY
    });
  });

  it("says nothing about them when none is ticked", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    invokeMock.mockResolvedValue({});

    await api.mutationDeleteCheck(plan, "noBackup", null, false, NOTHING_TICKED);
    await api.mutationBackupStart(plan, "D:\\Backups", "standard", false, false, "t", "delete", NOTHING_TICKED);

    expect(invokeMock).toHaveBeenNthCalledWith(1, "mutation_delete_check", {
      request: {
        plan,
        mode: "noBackup",
        backupId: null
      }
    });
    expect(invokeMock).toHaveBeenNthCalledWith(2, "mutation_backup_start", {
      plan,
      destinationRoot: "D:\\Backups",
      level: "standard",
      allowSameVolume: false,
      includeProtected: false,
      token: "t",
      purpose: "delete"
    });
  });
});
