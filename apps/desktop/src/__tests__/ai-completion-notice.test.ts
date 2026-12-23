import { describe, expect, it } from "vitest";

import { aiCompletionNotices, type AiWatchedRuns } from "../aiCompletionNotice";
import type { AiTask } from "../aiTasks";

const task = (extra: Partial<AiTask> & Pick<AiTask, "key" | "status">): AiTask => ({
  kind: "explain",
  title: "api.ts",
  seq: 1,
  runId: 1,
  ...extra
});

const none: AiWatchedRuns = new Map();
const nothingOpen: ReadonlySet<string> = new Set();

describe("announcing an AI answer that landed while you were elsewhere", () => {
  it("says nothing about a result that was already there when the shell started watching", () => {
    // Otherwise every navigation would re-announce every answer of the session.
    const { notices } = aiCompletionNotices([task({ key: "explain:file:1", status: "done" })], none, nothingOpen);
    expect(notices).toEqual([]);
  });

  it("announces a task it watched go from pending to done", () => {
    const pending = aiCompletionNotices([task({ key: "explain:file:1", status: "pending" })], none, nothingOpen);
    expect(pending.notices).toEqual([]);
    expect(pending.watched.get("explain:file:1")).toBe(1);

    const { notices } = aiCompletionNotices(
      [task({ key: "explain:file:1", status: "done", result: "..." })],
      pending.watched,
      nothingOpen
    );
    expect(notices).toHaveLength(1);
    expect(notices[0].title).toBe("Your explanation is ready");
    expect(notices[0].detail).toBe("api.ts");
    expect(notices[0].failed).toBe(false);
  });

  it("stays quiet when the open panel is already showing that exact answer", () => {
    const watched = new Map([["explain:file:1", 1]]);
    const { notices } = aiCompletionNotices(
      [task({ key: "explain:file:1", status: "done" })],
      watched,
      new Set(["explain:file:1", "review:file:1"])
    );
    expect(notices).toEqual([]);
  });

  it("announces a failure too, naming what went wrong", () => {
    const watched = new Map([["review:file:4", 2]]);
    const { notices } = aiCompletionNotices(
      [task({ key: "review:file:4", kind: "review", status: "error", runId: 2, error: "no model configured" })],
      watched,
      nothingOpen
    );
    expect(notices[0].title).toBe("Couldn't finish the list of risks to check");
    expect(notices[0].detail).toContain("no model configured");
    expect(notices[0].failed).toBe(true);
  });

  it("never announces the same finished run twice", () => {
    const watched = new Map([["explain:file:1", 1]]);
    const first = aiCompletionNotices([task({ key: "explain:file:1", status: "done" })], watched, nothingOpen);
    expect(first.notices).toHaveLength(1);
    const second = aiCompletionNotices([task({ key: "explain:file:1", status: "done" })], first.watched, nothingOpen);
    expect(second.notices).toEqual([]);
  });

  it("ignores a stale run: re-asking the same question must not fire the old answer", () => {
    const watched = new Map([["explain:file:1", 1]]);
    const { notices } = aiCompletionNotices(
      [task({ key: "explain:file:1", status: "done", runId: 7 })],
      watched,
      nothingOpen
    );
    expect(notices).toEqual([]);
  });

  it("leaves project summaries alone — they report in the card that asked", () => {
    const watched = new Map([["summary:3", 1]]);
    const { notices } = aiCompletionNotices(
      [task({ key: "summary:3", kind: "summary", status: "done" })],
      watched,
      nothingOpen
    );
    expect(notices).toEqual([]);
  });

  it("carries the target through, so the notice can offer a way back", () => {
    const watched = new Map([["explain:file:9", 1]]);
    const reopen = { kind: "file", nodeId: 9, path: "C:\p\api.ts" } as const;
    const { notices } = aiCompletionNotices(
      [task({ key: "explain:file:9", status: "done", reopen })],
      watched,
      nothingOpen
    );
    expect(notices[0].reopen).toEqual(reopen);
  });
});
