import { afterEach, describe, expect, it, vi } from "vitest";

const harness = vi.hoisted(() => ({
  effects: [] as (() => (() => void) | undefined)[],
  refs: [] as { current: unknown }[],
  restore: vi.fn(),
  focus: vi.fn()
}));
vi.mock("react", () => ({
  useRef: (current: unknown) => { const ref = { current }; harness.refs.push(ref); return ref; },
  useLayoutEffect: (effect: () => (() => void) | undefined) => { harness.effects.push(effect); },
  useCallback: (callback: unknown) => callback
}));
vi.mock("../dialogFocus", () => ({
  dialogFocusableElements: () => [],
  focusDialogInitialControl: harness.focus,
  moveDialogFocus: () => false,
  restoreDialogFocus: harness.restore,
  topmostDialog: (dialogs: unknown[]) => dialogs.at(-1)
}));
import { useDialogFocusTrap } from "../useDialogFocusTrap";

afterEach(() => { vi.unstubAllGlobals(); vi.clearAllMocks(); harness.effects.length = 0; harness.refs.length = 0; });

describe("dialog effect lifecycle", () => {
  it("keeps the real opener through StrictMode setup/cleanup/setup instead of recapturing Next", async () => {
    class Element {}
    vi.stubGlobal("HTMLElement", Element);
    const opener = new Element();
    const next = new Element();
    const document = { activeElement: opener };
    vi.stubGlobal("document", document);
    const dialog = new Element();
    harness.focus.mockImplementation(() => { document.activeElement = next; });
    useDialogFocusTrap(vi.fn());
    harness.refs[0].current = dialog;
    const cleanupFirst = harness.effects[0]()!;
    expect(document.activeElement).toBe(next);
    cleanupFirst();
    const cleanupSecond = harness.effects[0]()!;
    await Promise.resolve();
    expect(harness.restore).not.toHaveBeenCalled();
    cleanupSecond();
    await Promise.resolve();
    expect(harness.restore).toHaveBeenCalledOnce();
    expect(harness.restore.mock.calls[0][0] === dialog).toBe(true);
    expect(harness.restore.mock.calls[0][1] === opener).toBe(true);
    expect(harness.restore.mock.calls[0][2]).toEqual([]);
  });

  it("passes a replay resolver to post-commit restoration without resolving it during setup", async () => {
    class Element {}
    vi.stubGlobal("HTMLElement", Element);
    vi.stubGlobal("document", { activeElement: new Element() });
    const resolve = vi.fn(() => null);
    const dialog = new Element();
    useDialogFocusTrap(vi.fn(), resolve);
    harness.refs[0].current = dialog;
    const cleanup = harness.effects[0]()!;
    expect(resolve).not.toHaveBeenCalled();
    cleanup();
    await Promise.resolve();
    expect(harness.restore).toHaveBeenCalledOnce();
    expect(harness.restore.mock.calls[0][0] === dialog).toBe(true);
    expect(harness.restore.mock.calls[0][1] === resolve).toBe(true);
    expect(harness.restore.mock.calls[0][2]).toEqual([]);
  });
});
