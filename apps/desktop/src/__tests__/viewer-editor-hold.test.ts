// The Viewer editor's hold, tested by behaviour: the real flows
// (runViewerPutBackFlow, withViewerEditorHold around runViewerCloseFlow) with
// injected async steps, driven against the real Viewer reducer.
import { describe, expect, it, vi } from "vitest";

import { viewerPathKey } from "../standalone/standaloneRouting";
import { INITIAL_VIEWER_STATE, viewerDraftDirty, viewerReducer, type ViewerAction, type ViewerState } from "../standalone/standaloneSession";
import {
  runViewerPutBackFlow,
  takeViewerHold,
  viewerEditorHeld,
  viewerHoldReleased,
  viewerHoldTaken,
  withViewerEditorHold,
  type ViewerHolds
} from "../standalone/viewerEditorHold";
import { runViewerCloseFlow } from "../views/StandaloneDocumentView";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}

const PATH = "C:\\notes\\plan.md";
const KEY = viewerPathKey(PATH);

/** A live Viewer: the real reducer, read the way the view reads it after an await. */
function liveViewer(typed?: string) {
  const actions: ViewerAction[] = [
    { type: "openFile", path: PATH, resolved: true, seq: 1 },
    { type: "editOn", key: KEY },
    { type: "draftStart", key: KEY, baseline: "A\n", baselineHash: "h-A" },
    ...(typed === undefined ? [] : [{ type: "draftChange", key: KEY, text: typed } as ViewerAction])
  ];
  const ref: { current: ViewerState } = { current: actions.reduce(viewerReducer, INITIAL_VIEWER_STATE) };
  return {
    ref,
    dispatch: (action: ViewerAction) => { ref.current = viewerReducer(ref.current, action); },
    draft: () => ref.current.session?.drafts[KEY]
  };
}

/** Holds kept the way the view keeps them (a state setter taking an updater). */
function holdStore() {
  let holds: ViewerHolds = {};
  return {
    hold: (key: string) => takeViewerHold((change) => { holds = change(holds); }, key),
    held: (key: string) => viewerEditorHeld(holds, key),
    holds: () => holds
  };
}

describe("the hold's counts", () => {
  it("counts holds per file; a release lets go of one, once", () => {
    let holds: ViewerHolds = {};
    holds = viewerHoldTaken(holds, "a");
    holds = viewerHoldTaken(holds, "a");
    holds = viewerHoldTaken(holds, "b");
    expect(holds).toEqual({ a: 2, b: 1 });
    holds = viewerHoldReleased(holds, "a");
    expect(viewerEditorHeld(holds, "a")).toBe(true);
    holds = viewerHoldReleased(holds, "a");
    expect(holds).toEqual({ b: 1 });
    // Releasing what isn't held never goes negative.
    expect(viewerHoldReleased({}, "a")).toEqual({});
  });

  it("a release given twice releases once, so another flow's hold stays", () => {
    const store = holdStore();
    const first = store.hold(KEY);
    const second = store.hold(KEY);
    first();
    first();
    expect(store.held(KEY)).toBe(true);
    second();
    expect(store.held(KEY)).toBe(false);
    expect(store.holds()).toEqual({});
  });
});

describe("a put back holds the editor (runViewerPutBackFlow)", () => {
  it("takes the hold before its first await and keeps it until it settles", async () => {
    const store = holdStore();
    const viewer = liveViewer();
    const answer = deferred<boolean>();
    const write = deferred<{ afterHash: string }>();
    const heldWhen: Record<string, boolean> = {};
    const flow = runViewerPutBackFlow({
      hold: () => store.hold(KEY),
      currentDraft: viewer.draft,
      confirm: () => { heldWhen.asked = store.held(KEY); return answer.promise; },
      putBack: () => { heldWhen.writing = store.held(KEY); return write.promise; },
      settle: () => { heldWhen.settling = store.held(KEY); }
    });
    // Synchronously, before anything was awaited.
    expect(store.held(KEY)).toBe(true);
    expect(heldWhen.asked).toBe(true);
    answer.resolve(true);
    await vi.waitFor(() => expect(heldWhen.writing).toBe(true));
    write.resolve({ afterHash: "h-B" });
    expect(await flow).toEqual({ status: "restored", result: { afterHash: "h-B" }, keptTyping: false });
    expect(heldWhen.settling).toBe(true);
    expect(store.held(KEY)).toBe(false);
  });

  it("releases on Cancel, without writing", async () => {
    const store = holdStore();
    const putBack = vi.fn(async () => ({}));
    const settle = vi.fn();
    const outcome = await runViewerPutBackFlow({ hold: () => store.hold(KEY), currentDraft: liveViewer().draft, confirm: async () => false, putBack, settle });
    expect(outcome).toEqual({ status: "cancelled" });
    expect(putBack).not.toHaveBeenCalled();
    expect(settle).toHaveBeenCalledWith({ status: "cancelled" });
    expect(store.holds()).toEqual({});
  });

  it("releases when the write fails, and says it failed while still held", async () => {
    const store = holdStore();
    const failure = new Error("Not saved: the file changed on disk.");
    let heldWhileSettling = false;
    const outcome = await runViewerPutBackFlow({
      hold: () => store.hold(KEY),
      currentDraft: liveViewer().draft,
      confirm: async () => true,
      putBack: async () => { throw failure; },
      settle: () => { heldWhileSettling = store.held(KEY); }
    });
    expect(outcome).toEqual({ status: "failed", error: failure });
    expect(heldWhileSettling).toBe(true);
    expect(store.holds()).toEqual({});
  });

  it("releases when the question or the settling throws", async () => {
    const store = holdStore();
    await expect(runViewerPutBackFlow({ hold: () => store.hold(KEY), currentDraft: liveViewer().draft, confirm: async () => { throw new Error("dialog gone"); }, putBack: async () => ({}) })).rejects.toThrow("dialog gone");
    expect(store.holds()).toEqual({});
    await expect(runViewerPutBackFlow({ hold: () => store.hold(KEY), currentDraft: liveViewer().draft, confirm: async () => true, putBack: async () => ({}), settle: () => { throw new Error("render"); } })).rejects.toThrow("render");
    expect(store.holds()).toEqual({});
  });

  it("text typed while it ran is kept, never replaced, and Save waits for the person's choice", async () => {
    const store = holdStore();
    const viewer = liveViewer();
    const answer = deferred<boolean>();
    const flow = runViewerPutBackFlow({
      hold: () => store.hold(KEY),
      currentDraft: viewer.draft,
      confirm: () => answer.promise,
      putBack: async () => ({ afterHash: "h-restored" }),
      // As the view settles it: kept typing stays, bound to the text it was typed over.
      settle: (outcome) => {
        if (outcome.status !== "restored") return;
        viewer.dispatch(outcome.keptTyping ? { type: "restored", key: KEY, keepDraft: true } : { type: "restored", key: KEY });
      }
    });
    // Typed after the question opened (before the read-only hold reached the screen).
    viewer.dispatch({ type: "draftChange", key: KEY, text: "A\nB\n" });
    answer.resolve(true);
    const outcome = await flow;
    expect(outcome).toMatchObject({ status: "restored", keptTyping: true });
    expect(viewer.draft()).toMatchObject({ text: "A\nB\n", baselineHash: "h-A", afterPutBack: true });
    expect(store.holds()).toEqual({});
  });

  it("with nothing typed, the editor takes the text put back (as before)", async () => {
    const viewer = liveViewer();
    const outcome = await runViewerPutBackFlow({
      hold: () => () => undefined,
      currentDraft: viewer.draft,
      confirm: async () => true,
      putBack: async () => ({}),
      settle: (result) => { if (result.status === "restored" && !result.keptTyping) viewer.dispatch({ type: "restored", key: KEY }); }
    });
    expect(outcome).toMatchObject({ keptTyping: false });
    expect(viewer.draft()).toBeUndefined();
  });

  it("two put backs of one file: the first to end leaves the other's hold", async () => {
    const store = holdStore();
    const first = deferred<boolean>();
    const second = deferred<boolean>();
    const a = runViewerPutBackFlow({ hold: () => store.hold(KEY), currentDraft: () => undefined, confirm: () => first.promise, putBack: async () => ({}) });
    const b = runViewerPutBackFlow({ hold: () => store.hold(KEY), currentDraft: () => undefined, confirm: () => second.promise, putBack: async () => ({}) });
    expect(store.holds()).toEqual({ [KEY]: 2 });
    first.resolve(false);
    await a;
    expect(store.held(KEY)).toBe(true);
    second.resolve(false);
    await b;
    expect(store.holds()).toEqual({});
  });
});

describe("a close holds the editor (withViewerEditorHold around runViewerCloseFlow)", () => {
  it("holds from before the first await to the end, and asks again about text typed meanwhile", async () => {
    const store = holdStore();
    const viewer = liveViewer("A typed\n");
    const answers = [deferred<boolean>(), deferred<boolean>()];
    let asked = 0;
    const saved: string[] = [];
    const closing = withViewerEditorHold(() => store.hold(KEY), () => runViewerCloseFlow({
      currentDraft: viewer.draft,
      persist: async (draft) => { saved.push(draft.text); return true; },
      confirm: () => answers[asked++].promise
    }));
    expect(store.held(KEY)).toBe(true);
    await vi.waitFor(() => expect(asked).toBe(1));
    viewer.dispatch({ type: "draftChange", key: KEY, text: "A typed\nB\n" });
    answers[0].resolve(true);
    await vi.waitFor(() => expect(asked).toBe(2));
    expect(store.held(KEY)).toBe(true);
    answers[1].resolve(true);
    expect(await closing).toEqual({ close: true, text: "A typed\nB\n", discardStored: false });
    expect(saved).toEqual(["A typed\n", "A typed\nB\n"]);
    expect(viewerDraftDirty(viewer.draft())).toBe(true);
    expect(store.holds()).toEqual({});
  });

  it("releases when keeping the draft throws, and the text stays", async () => {
    const store = holdStore();
    const viewer = liveViewer("A typed\n");
    await expect(withViewerEditorHold(() => store.hold(KEY), () => runViewerCloseFlow({
      currentDraft: viewer.draft,
      persist: async () => { throw new Error("disk full"); },
      confirm: async () => true
    }))).rejects.toThrow("disk full");
    expect(store.holds()).toEqual({});
    expect(viewer.draft()?.text).toBe("A typed\n");
  });

  it("releases on Keep editing", async () => {
    const store = holdStore();
    const viewer = liveViewer("A typed\n");
    expect(await withViewerEditorHold(() => store.hold(KEY), () => runViewerCloseFlow({ currentDraft: viewer.draft, persist: async () => true, confirm: async () => false }))).toEqual({ close: false });
    expect(store.holds()).toEqual({});
  });
});
