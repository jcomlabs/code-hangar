import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const harness = vi.hoisted(() => ({
  effect: null as null | (() => (() => void) | undefined),
  listener: null as null | ((event: { payload: { requestId: number; quit: boolean; nativeQuestionOpen?: boolean } }) => void),
  native: true,
  invoke: vi.fn(),
  unlisten: vi.fn(),
  // Every ref the hook made, so a test can play App re-rendering with a new status line.
  refs: [] as Array<{ current: unknown }>
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: harness.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (_event: string, listener: typeof harness.listener) => {
    harness.listener = listener;
    return harness.unlisten;
  }
}));
vi.mock("../api", () => ({ hasTauriRuntime: () => harness.native }));
vi.mock("react", () => ({
  useEffect: (effect: NonNullable<typeof harness.effect>) => { harness.effect = effect; },
  useRef: (current: unknown) => {
    const ref = { current };
    harness.refs.push(ref);
    return ref;
  },
  useState: (initial: unknown) => [typeof initial === "function" ? initial() : initial, vi.fn()]
}));

import { beginFileWrite, editsPaused, hasPendingFileWrites, setEditCloseReady, setEditClosing } from "../editLifecycle";
import {
  CLOSE_ANYWAY_AFTER_MS,
  closeAnywayMessage,
  closeBlockedMessage,
  moveActivityLabel,
  moveScopeFileCount,
  namedFileList,
  questionTitle,
  unsavedChangesCloseMessage,
  useNativeCloseGuard,
  viewerCloseDraftNames,
  WINDOWS_QUESTION_CLOSE_MESSAGE,
  type CloseBlocker
} from "../useNativeCloseGuard";
import { INITIAL_VIEWER_STATE, viewerReducer, viewerUnkeptCount, type ViewerAction, type ViewerState } from "../standalone/standaloneSession";

let cleanup: (() => void) | undefined;
async function settle() {
  for (let turn = 0; turn < 8; turn += 1) await Promise.resolve();
}
function mount(draftCount: number, overrides: { activities?: CloseBlocker[]; question?: string | null; draftNames?: string[]; keptDraftNames?: string[]; currentStatus?: string } = {}) {
  const props = {
    draftCount,
    draftNames: overrides.draftNames,
    keptDraftNames: overrides.keptDraftNames,
    currentStatus: overrides.currentStatus,
    activities: overrides.activities ?? [],
    question: overrides.question ?? null,
    onQuestionWaiting: vi.fn(),
    confirmDiscard: vi.fn(async (_message: string) => false),
    confirmCloseAnyway: vi.fn(async (_message: string) => false),
    onStatus: vi.fn(),
    pendingRef: { current: false }
  };
  // eslint-disable-next-line react-hooks/rules-of-hooks -- React's lifecycle is explicitly mocked; no renderer is involved.
  useNativeCloseGuard(props);
  cleanup = harness.effect?.();
  return props;
}

beforeEach(() => {
  harness.invoke.mockReset().mockResolvedValue(undefined);
  harness.unlisten.mockReset();
  harness.effect = null;
  harness.listener = null;
  harness.native = true;
  harness.refs = [];
  cleanup = undefined;
  setEditClosing(false);
  setEditCloseReady(false);
});
afterEach(() => {
  cleanup?.();
  setEditClosing(false);
  setEditCloseReady(false);
});

describe("native close listener and acknowledgement coordination", () => {
  it("keeps all write leases blocked until the native readiness acknowledgement", async () => {
    let acknowledge: (() => void) | undefined;
    harness.invoke.mockImplementation((command: string) => command === "resident_close_ready"
      ? new Promise<void>((resolve) => { acknowledge = resolve; })
      : Promise.resolve());
    mount(0);
    expect(() => beginFileWrite("Saving notes.md")).toThrow("waiting for window-close protection");
    await settle();
    expect(() => beginFileWrite("Saving notes.md")).toThrow("waiting for window-close protection");
    acknowledge?.();
    await settle();
    const release = beginFileWrite("Saving notes.md");
    expect(hasPendingFileWrites()).toBe(true);
    release();
    cleanup?.();
    expect(() => beginFileWrite("Saving notes.md")).toThrow("waiting for window-close protection");
  });

  it("keeps write leases blocked if native readiness fails", async () => {
    harness.invoke.mockRejectedValue(new Error("readiness unavailable"));
    const props = mount(0);
    await settle();
    expect(props.onStatus).toHaveBeenCalledWith(expect.stringContaining("readiness unavailable"));
    expect(() => beginFileWrite("Saving notes.md")).toThrow("waiting for window-close protection");
    expect(hasPendingFileWrites()).toBe(false);
  });

  it("does not reopen the write gate after an unmounted listener acknowledges late", async () => {
    let acknowledge: (() => void) | undefined;
    harness.invoke.mockImplementation(() => new Promise<void>((resolve) => { acknowledge = resolve; }));
    mount(0);
    await settle();
    cleanup?.();
    acknowledge?.();
    await settle();
    expect(() => beginFileWrite("Saving notes.md")).toThrow("waiting for window-close protection");
  });

  it("allows explicit browser rehearsal without a native readiness command", () => {
    harness.native = false;
    mount(0);
    beginFileWrite("Saving notes.md")();
    expect(harness.invoke).not.toHaveBeenCalled();
    cleanup?.();
    expect(() => beginFileWrite("Saving notes.md")).toThrow("waiting for window-close protection");
  });

  it("handles an outstanding request replayed only after its listener is installed", async () => {
    harness.invoke.mockImplementation(async (command: string) => {
      if (command === "resident_close_ready") {
        expect(harness.listener).not.toBeNull();
        harness.listener?.({ payload: { requestId: 41, quit: true } });
      }
    });
    const props = mount(1);
    await settle();

    expect(props.confirmDiscard).toHaveBeenCalledWith(expect.stringContaining("when Code Hangar exits"));
    expect(harness.invoke).toHaveBeenCalledWith("resident_close_respond", { requestId: 41, allow: false });
    expect(harness.invoke).not.toHaveBeenCalledWith("resident_close_respond", { requestId: 41, allow: true });
    expect(props.pendingRef.current).toBe(false);
    expect(editsPaused()).toBe(false);
  });

  it("ignores an active duplicate but denies a distinct ID while the prior reply is settling", async () => {
    let finishFirst: (() => void) | undefined;
    harness.invoke.mockImplementation((command: string, args?: { requestId: number }) => {
      if (command === "resident_close_respond" && args?.requestId === 10) {
        return new Promise<void>((resolve) => { finishFirst = resolve; });
      }
      return Promise.resolve();
    });
    const props = mount(0);
    await settle();
    harness.listener?.({ payload: { requestId: 10, quit: false } });
    expect(props.pendingRef.current).toBe(true);
    expect(editsPaused()).toBe(true);
    harness.listener?.({ payload: { requestId: 10, quit: false } });
    harness.listener?.({ payload: { requestId: 11, quit: true } });

    const responses = harness.invoke.mock.calls.filter(([command]) => command === "resident_close_respond");
    expect(responses).toEqual([
      ["resident_close_respond", { requestId: 10, allow: true }],
      ["resident_close_respond", { requestId: 11, allow: false }]
    ]);
    expect(props.pendingRef.current).toBe(true);
    finishFirst?.();
    await settle();
    expect(props.pendingRef.current).toBe(false);
    expect(editsPaused()).toBe(false);
  });
});

describe("closing names exactly what it waits for", () => {
  async function ready(draftCount: number, overrides: Parameters<typeof mount>[1] = {}) {
    const props = mount(draftCount, overrides);
    await settle();
    return props;
  }
  async function close(requestId: number) {
    harness.listener?.({ payload: { requestId, quit: false } });
    await settle();
  }
  function answer(requestId: number) {
    return harness.invoke.mock.calls.find(([command, args]) => command === "resident_close_respond" && (args as { requestId: number }).requestId === requestId)?.[1];
  }

  it("names each pending file write and running operation, with how long it has run", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    try {
      vi.setSystemTime(100_000);
      const props = await ready(0, { activities: [{ label: "Moving 3 items from Alpha to Recovery", startedAt: 98_000 }] });
      const release = beginFileWrite("Saving notes.md");
      vi.setSystemTime(112_000);
      await close(1);
      release();
      expect(answer(1)).toEqual({ requestId: 1, allow: false });
      expect(props.onStatus).toHaveBeenCalledWith(
        "Code Hangar is still: saving notes.md (12 s); moving 3 items from Alpha to Recovery (14 s). Wait for these to finish, then close. If they seem stuck, close again to choose Close anyway. The running tasks button at the top of the window shows each one and stops what is safe to stop."
      );
      expect(props.onStatus).not.toHaveBeenCalledWith(expect.stringContaining("saving a file"));
      expect(props.confirmCloseAnyway).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("closes normally when nothing runs, whatever any unconfirmed delete record says", async () => {
    // App passes no activity for an interrupted/unknown permanent-delete record:
    // it keeps new deletes off, but closing the window can't affect it.
    const props = await ready(0);
    await close(2);
    expect(answer(2)).toEqual({ requestId: 2, allow: true });
    expect(props.onStatus).not.toHaveBeenCalled();
  });

  it("offers Close anyway when the same work is still pending on the next attempt, naming what is interrupted", async () => {
    const activity = { label: "Deleting 4 items permanently", startedAt: Date.now() };
    const props = await ready(2, { activities: [activity] });
    await close(3);
    expect(answer(3)).toEqual({ requestId: 3, allow: false });
    expect(props.confirmCloseAnyway).not.toHaveBeenCalled();

    props.confirmCloseAnyway.mockResolvedValueOnce(false);
    await close(4);
    expect(props.confirmCloseAnyway).toHaveBeenCalledTimes(1);
    const question = props.confirmCloseAnyway.mock.calls[0][0] as string;
    expect(question).toContain("Code Hangar is still: deleting 4 items permanently");
    expect(question).toContain("If you close now, this is interrupted.");
    expect(question).toContain("Your 2 unsaved changes are thrown away too.");
    expect(question).toContain("Code Hangar checks and recovers interrupted work the next time it starts.");
    expect(answer(4)).toEqual({ requestId: 4, allow: false });

    props.confirmCloseAnyway.mockResolvedValueOnce(true);
    await close(5);
    expect(answer(5)).toEqual({ requestId: 5, allow: true });
    // Close anyway already said the unsaved changes go; it isn't asked twice.
    expect(props.confirmDiscard).not.toHaveBeenCalled();
  });

  it("offers Close anyway on the first attempt once the work has run for a long time", async () => {
    const props = await ready(0, { activities: [{ label: "Backing up Alpha", startedAt: Date.now() - CLOSE_ANYWAY_AFTER_MS - 1_000 }] });
    props.confirmCloseAnyway.mockResolvedValueOnce(true);
    await close(6);
    expect(props.confirmCloseAnyway).toHaveBeenCalledWith(expect.stringContaining("backing up Alpha"));
    expect(answer(6)).toEqual({ requestId: 6, allow: true });
  });

  it("does not offer Close anyway when the pending work changed between attempts", async () => {
    const activities: CloseBlocker[] = [{ label: "Backing up Alpha", startedAt: Date.now() }];
    const props = await ready(0, { activities });
    await close(7);
    activities.splice(0, 1, { label: "Moving 1 item from Alpha to Recovery", startedAt: Date.now() });
    await close(8);
    expect(props.confirmCloseAnyway).not.toHaveBeenCalled();
    expect(props.onStatus).toHaveBeenLastCalledWith(expect.stringContaining("moving 1 item from Alpha to Recovery"));
    expect(answer(8)).toEqual({ requestId: 8, allow: false });
  });

  it("names an open question instead of calling it saving, and brings it forward", async () => {
    const props = await ready(1, { question: questionTitle("Restore notes.md to where it was?\n\nCode Hangar moves it back.") });
    await close(9);
    expect(props.onStatus).toHaveBeenCalledWith("A question is waiting for your answer: Restore notes.md to where it was? Answer it, then close.");
    expect(props.onQuestionWaiting).toHaveBeenCalledTimes(1);
    expect(props.confirmCloseAnyway).not.toHaveBeenCalled();
    expect(props.confirmDiscard).not.toHaveBeenCalled();
    expect(answer(9)).toEqual({ requestId: 9, allow: false });
  });

  it("keeps the unsaved-changes question unchanged when nothing is pending", async () => {
    const props = await ready(1);
    props.confirmDiscard.mockResolvedValueOnce(true);
    await close(10);
    expect(props.confirmDiscard).toHaveBeenCalledWith(expect.stringContaining("You have 1 unsaved change. If you close now, it's thrown away when this window closes."));
    expect(answer(10)).toEqual({ requestId: 10, allow: true });
  });

  it("formats a single item and long durations", () => {
    expect(closeBlockedMessage([{ label: "Saving notes.md", startedAt: 0 }], 125_000))
      .toBe("Code Hangar is still: saving notes.md (2 min 5 s). Wait for it to finish, then close. If it seems stuck, close again to choose Close anyway. The running tasks button at the top of the window shows it and stops what is safe to stop.");
    expect(questionTitle("x".repeat(200))).toHaveLength(140);
  });
});

describe("the close question names the files and never counts a kept draft", () => {
  async function ready(draftCount: number, overrides: Parameters<typeof mount>[1] = {}) {
    const props = mount(draftCount, overrides);
    await settle();
    return props;
  }
  async function close(requestId: number) {
    harness.listener?.({ payload: { requestId, quit: false } });
    await settle();
  }
  function answer(requestId: number) {
    return harness.invoke.mock.calls.find(([command, args]) => command === "resident_close_respond" && (args as { requestId: number }).requestId === requestId)?.[1];
  }

  it("names up to three files, then says how many more", async () => {
    const props = await ready(5, { draftNames: ["notes.md", "plan.md", "todo.md", "a.md", "b.md"] });
    await close(20);
    expect(props.confirmDiscard).toHaveBeenCalledWith(
      "You have 5 unsaved changes in notes.md, plan.md, todo.md and 2 more. If you close now, they're thrown away when this window closes. Your files stay as they are."
    );
    expect(namedFileList(["notes.md"])).toBe("notes.md");
    expect(namedFileList(["a.md", "b.md"])).toBe("a.md and b.md");
    expect(namedFileList(["a.md", "b.md", "c.md"])).toBe("a.md, b.md and c.md");
    // Two values in one file are two changes in one named file.
    expect(unsavedChangesCloseMessage(2, true, ["package.json", "package.json"]))
      .toBe("You have 2 unsaved changes in package.json. If you close now, they're thrown away when Code Hangar exits. Your files stay as they are.");
  });

  it("says a Viewer change already kept as a draft is kept, and doesn't count it as thrown away", async () => {
    const props = await ready(1, { draftNames: ["notes.md"], keptDraftNames: ["todo.md"] });
    await close(21);
    const question = props.confirmDiscard.mock.calls[0][0] as string;
    expect(question).toContain("You have 1 unsaved change in notes.md.");
    expect(question).toContain("Your Viewer draft of todo.md is already kept in Code Hangar and comes back when you open it in the Viewer again.");
    expect(question).not.toMatch(/todo\.md[^.]*thrown away/);
  });

  it("closes without asking when the only changes are Viewer drafts already kept", async () => {
    const props = await ready(0, { keptDraftNames: ["todo.md"] });
    await close(22);
    expect(props.confirmDiscard).not.toHaveBeenCalled();
    expect(answer(22)).toEqual({ requestId: 22, allow: true });
  });

  it("counts and names Viewer changes the same way: a kept draft is never among those lost", () => {
    const run = (actions: ViewerAction[], start: ViewerState = INITIAL_VIEWER_STATE) => actions.reduce(viewerReducer, start);
    const one = "c:/a/one.md";
    const two = "c:/a/two.md";
    let state = run([
      { type: "openFile", path: "C:\\a\\one.md", resolved: true, seq: 1 },
      { type: "openFile", path: "C:\\a\\two.md", resolved: true, seq: 2 },
      { type: "draftStart", key: one, baseline: "a", baselineHash: "h1" },
      { type: "draftChange", key: one, text: "b" },
      { type: "draftStart", key: two, baseline: "x", baselineHash: "h2" },
      { type: "draftChange", key: two, text: "y" },
      { type: "draftKept", key: two, text: "y" }
    ]);
    expect(viewerUnkeptCount(state)).toBe(1);
    expect(viewerCloseDraftNames(state.session)).toEqual({ unkept: ["one.md"], kept: ["two.md"] });
    // Typing again after the draft was kept: that text isn't kept yet.
    state = viewerReducer(state, { type: "draftChange", key: two, text: "yz" });
    expect(viewerUnkeptCount(state)).toBe(2);
    expect(viewerCloseDraftNames(state.session)).toEqual({ unkept: ["one.md", "two.md"], kept: [] });
    expect(viewerCloseDraftNames(null)).toEqual({ unkept: [], kept: [] });
  });

  it("names the files in Close anyway too", () => {
    const message = closeAnywayMessage([{ label: "Backing up Alpha" }], Date.now(), 2, ["notes.md", "plan.md"]);
    expect(message).toContain("Your 2 unsaved changes in notes.md and plan.md are thrown away too.");
  });
});

describe("closing while a Windows question is open", () => {
  async function ready(overrides: Parameters<typeof mount>[1] = {}) {
    const props = mount(1, overrides);
    await settle();
    return props;
  }
  function answer(requestId: number) {
    return harness.invoke.mock.calls.find(([command, args]) => command === "resident_close_respond" && (args as { requestId: number }).requestId === requestId)?.[1];
  }

  it("points at the Windows window and asks nothing here when the backend says one is open", async () => {
    const props = await ready({ activities: [{ label: "Moving the folder movebatch (40 files) to Recovery", startedAt: Date.now() - 60_000 }] });
    harness.listener?.({ payload: { requestId: 30, quit: false, nativeQuestionOpen: true } });
    await settle();
    expect(props.onStatus).toHaveBeenCalledWith("Code Hangar is waiting for your answer in a Windows window. Answer it there, then close.");
    expect(props.onStatus).toHaveBeenCalledTimes(1);
    expect(props.confirmCloseAnyway).not.toHaveBeenCalled();
    expect(props.confirmDiscard).not.toHaveBeenCalled();
    expect(props.onQuestionWaiting).not.toHaveBeenCalled();
    expect(answer(30)).toEqual({ requestId: 30, allow: false });
  });

  it("does the same while a move is still only waiting for its Windows answer, with no time counted", async () => {
    const props = await ready({ activities: [{ label: "Moving the folder movebatch (40 files) to Recovery", startedAt: Date.now() - 60_000, awaitingWindows: true }] });
    harness.listener?.({ payload: { requestId: 31, quit: false } });
    await settle();
    expect(props.onStatus).toHaveBeenCalledWith(WINDOWS_QUESTION_CLOSE_MESSAGE);
    expect(props.onStatus).not.toHaveBeenCalledWith(expect.stringContaining(" s)"));
    expect(props.confirmCloseAnyway).not.toHaveBeenCalled();
    expect(answer(31)).toEqual({ requestId: 31, allow: false });
  });
});

describe("a blocked close keeps its time current", () => {
  function latestProps(onStatus: unknown) {
    return harness.refs.find((ref) => (ref.current as { onStatus?: unknown } | null)?.onStatus === onStatus) as { current: { currentStatus?: string; activities: CloseBlocker[] } };
  }

  it("counts on each second while its message is the one shown, and stops when anything else is shown", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(200_000);
      const props = mount(0, { activities: [{ label: "Moving the folder movebatch (40 files) to Recovery", startedAt: 187_000 }], currentStatus: "" });
      await settle();
      // App shows whatever onStatus gives it: play that back into the hook's latest props.
      const latest = latestProps(props.onStatus);
      props.onStatus.mockImplementation((message: string) => { latest.current.currentStatus = message; });
      harness.listener?.({ payload: { requestId: 40, quit: false } });
      await settle();
      expect(props.onStatus).toHaveBeenLastCalledWith(expect.stringContaining("moving the folder movebatch (40 files) to Recovery (13 s)"));
      await vi.advanceTimersByTimeAsync(1_000);
      expect(props.onStatus).toHaveBeenLastCalledWith(expect.stringContaining("(14 s)"));
      await vi.advanceTimersByTimeAsync(1_000);
      expect(props.onStatus).toHaveBeenLastCalledWith(expect.stringContaining("(15 s)"));
      // Something else took the status line: the count stops and never writes over it.
      latest.current.currentStatus = "Moved 40 files to the recovery folder.";
      const calls = props.onStatus.mock.calls.length;
      await vi.advanceTimersByTimeAsync(3_000);
      expect(props.onStatus).toHaveBeenCalledTimes(calls);
    } finally {
      vi.useRealTimers();
    }
  });

  it("stops counting when the work it names is done", async () => {
    vi.useFakeTimers();
    try {
      const props = mount(0, { activities: [{ label: "Backing up Alpha", startedAt: Date.now() }], currentStatus: "" });
      await settle();
      const latest = latestProps(props.onStatus);
      props.onStatus.mockImplementation((message: string) => { latest.current.currentStatus = message; });
      harness.listener?.({ payload: { requestId: 41, quit: false } });
      await settle();
      const calls = props.onStatus.mock.calls.length;
      latest.current.activities = [];
      await vi.advanceTimersByTimeAsync(3_000);
      expect(props.onStatus).toHaveBeenCalledTimes(calls);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("a running move is named for what it is", () => {
  it("says folder or project and the files the confirmation counted", () => {
    expect(moveActivityLabel({ kind: "directory", displayName: "movebatch" }, 40)).toBe("Moving the folder movebatch (40 files) to Recovery");
    expect(moveActivityLabel({ kind: "project", displayName: "Alpha" }, 1)).toBe("Moving the project Alpha (1 file) to Recovery");
    expect(moveActivityLabel({ kind: "file", displayName: "notes.md" }, 1)).toBe("Moving notes.md to Recovery");
    expect(moveActivityLabel({ kind: "directory", displayName: "movebatch" }, null)).toBe("Moving the folder movebatch to Recovery");
    expect(moveActivityLabel({ kind: "directory", displayName: "big" }, 12_345)).toBe("Moving the folder big (12,345 files) to Recovery");
    expect(moveScopeFileCount({ fileCount: 38, protectedFileCount: 2 }, true)).toBe(40);
    expect(moveScopeFileCount({ fileCount: 38, protectedFileCount: 2 }, false)).toBe(38);
    expect(moveScopeFileCount(undefined, true)).toBeNull();
  });
});
