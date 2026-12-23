import { describe, expect, it, vi } from "vitest";
import { AiAppHistory } from "../views/AiAppHistory";

const hook = vi.hoisted(() => ({
  effect: () => (() => {}) as () => void,
  deps: [] as readonly unknown[],
  setState: vi.fn(),
  readHistory: vi.fn()
}));
vi.mock("react", async (original) => ({
  ...await original<typeof import("react")>(),
  useState: (initial: unknown) => [initial, hook.setState],
  useEffect: (effect: () => () => void, deps: readonly unknown[]) => {
    hook.effect = effect;
    hook.deps = deps;
  }
}));
vi.mock("../connectorApi", () => ({ connectorApi: { automationActivityForApp: hook.readHistory } }));

describe("an open connected app history", () => {
  it("reads again when its own request leaves the queue and ignores the superseded response", async () => {
    let previous: readonly unknown[] | null = null;
    let cleanup: (() => void) | undefined;
    function render(pendingRequests: { id: number; agentId: number }[]) {
      AiAppHistory({ agentId: 31, appName: "Fixture Writer", labelFor: (value) => value, pendingRequests });
      if (!previous || hook.deps.some((dep, i) => dep !== previous?.[i])) {
        cleanup?.();
        previous = hook.deps;
        cleanup = hook.effect();
      }
    }
    let releaseFirst!: (value: unknown[]) => void;
    hook.readHistory.mockImplementationOnce(() => new Promise((resolve) => { releaseFirst = resolve; }))
      .mockResolvedValueOnce([{ method: "request_rejected", status: "denied" }]);
    render([{ id: 71, agentId: 31 }]);
    await vi.waitFor(() => expect(hook.readHistory).toHaveBeenCalledTimes(1));
    render([{ id: 99, agentId: 42 }, { id: 71, agentId: 31 }]);
    render([{ id: 71, agentId: 31 }]);
    expect(hook.readHistory).toHaveBeenCalledTimes(1);
    render([]);
    await vi.waitFor(() => expect(hook.setState).toHaveBeenCalledWith([{ method: "request_rejected", status: "denied" }]));
    expect(hook.readHistory.mock.calls).toEqual([[31, 100], [31, 100]]);
    releaseFirst([{ method: "request_comment_change", status: "allowed" }]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(hook.setState).not.toHaveBeenCalledWith([{ method: "request_comment_change", status: "allowed" }]);
    cleanup?.();
  });
});
