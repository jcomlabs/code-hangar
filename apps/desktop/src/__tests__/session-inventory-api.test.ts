import { afterEach, describe, expect, it, vi } from "vitest";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
import { api } from "../api";

afterEach(() => {
  invokeMock.mockReset();
  vi.unstubAllGlobals();
});

describe("session recovery scope", () => {
  it("keeps explicit discovery broad by default and opts startup into session metadata", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    invokeMock.mockResolvedValue({});
    await api.projectDiscoveryReport(500, true, false, false, 0);
    await api.projectDiscoveryReport(500, true, false, false, 0, true);
    expect(invokeMock).toHaveBeenNthCalledWith(1, "project_discovery_report", {
      limit: 500, sessionLimit: 0, includeLooseSessions: true,
      includeAgents: false, includeTechnicalCandidates: false, sessionInventoryOnly: false
    });
    expect(invokeMock).toHaveBeenNthCalledWith(2, "project_discovery_report", {
      limit: 500, sessionLimit: 0, includeLooseSessions: true,
      includeAgents: false, includeTechnicalCandidates: false, sessionInventoryOnly: true
    });
  });

  it("lets the backend choose every project-review checkpoint fact", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
    invokeMock.mockResolvedValue({
      projectId: 7,
      reviewedAt: "2026-10-04T12:00:00Z",
      sessionCutoffMs: 1,
      undatedSessionFingerprint: null,
      gitFingerprint: null,
      gitHead: null
    });

    await api.markProjectReviewed(7);

    expect(invokeMock).toHaveBeenCalledWith("mark_project_reviewed", { projectId: 7 });
  });
});
