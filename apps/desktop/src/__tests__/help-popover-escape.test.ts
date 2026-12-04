import { afterEach, describe, expect, it, vi } from "vitest";
import { HelpPopover } from "../ui";

const hook = vi.hoisted(() => ({
  open: true,
  setOpen: vi.fn(),
  modal: vi.fn<() => { contains: (target: unknown) => boolean } | null>(() => null),
  effects: [] as (() => void | (() => void))[],
  trigger: { focus: vi.fn(), contains: (target: unknown): boolean => target === hook.trigger }
}));
vi.mock("../useDialogFocusTrap", () => ({ activeApplicationDialog: hook.modal }));
vi.mock("react", async (original) => ({
  ...await original<typeof import("react")>(),
  useState: (initial: unknown) => [initial === false ? hook.open : initial, hook.setOpen],
  useRef: () => ({ current: hook.trigger }),
  useId: () => "help-note",
  useLayoutEffect: () => {},
  useEffect: (effect: () => void | (() => void)) => { hook.effects.push(effect); }
}));

function mountHelp(open = true) {
  const capture = new EventTarget();
  const bubble = new EventTarget();
  const phase = (useCapture?: boolean) => useCapture ? capture : bubble;
  vi.stubGlobal("window", {
    addEventListener: (key: string, listener: EventListener, useCapture?: boolean) => phase(useCapture).addEventListener(key, listener),
    removeEventListener: (key: string, listener: EventListener, useCapture?: boolean) => phase(useCapture).removeEventListener(key, listener)
  });
  // No portal required to exercise the open help's actual listener lifecycle.
  vi.stubGlobal("document", { querySelector: () => null, body: null });
  hook.open = open;
  HelpPopover({ title: "Running tasks", children: "Task help" });
  const cleanup = hook.effects.at(-1)!();
  const closeDialog = vi.fn();
  return {
    closeDialog,
    unmount: () => cleanup?.(),
    /** Keyboard focus arriving on `target`, as the window hears it. */
    focusMovesTo(target: unknown) {
      const event = new Event("focusin");
      Object.defineProperty(event, "target", { value: target });
      bubble.dispatchEvent(event);
    },
    press(key: string) {
      const event = Object.assign(new Event("keydown", { cancelable: true }), { key });
      capture.dispatchEvent(event);
      // The parent modal consumes Escape before a window bubble listener can see it.
      if (!event.cancelBubble && key === "Escape") { closeDialog(); event.stopPropagation(); }
      if (!event.cancelBubble) bubble.dispatchEvent(event);
      return event;
    }
  };
}

afterEach(() => { hook.effects.length = 0; hook.modal.mockReturnValue(null); vi.clearAllMocks(); vi.unstubAllGlobals(); });

describe("contextual help inside a modal", () => {
  it("closes help first, restores the help button and leaves the next Escape for the dialog", () => {
    const help = mountHelp();
    hook.modal.mockReturnValue({ contains: (element) => element === hook.trigger });
    expect(help.press("Tab").defaultPrevented).toBe(false);
    expect(help.press("Escape").defaultPrevented).toBe(true);
    expect(hook.setOpen).toHaveBeenCalledExactlyOnceWith(false);
    expect(hook.trigger.focus).toHaveBeenCalledExactlyOnceWith({ preventScroll: true });
    expect(help.closeDialog).not.toHaveBeenCalled();
    help.unmount();
    help.press("Escape");
    expect(help.closeDialog).toHaveBeenCalledOnce();
  });

  it("leaves Escape untouched when help has never opened", () => {
    const help = mountHelp(false);
    help.press("Escape");
    expect(help.closeDialog).toHaveBeenCalledOnce();
    expect(hook.setOpen).not.toHaveBeenCalled();
  });

  it("lets a newer modal handle Escape without focusing the covered help opener", () => {
    const help = mountHelp();
    hook.modal.mockReturnValue({ contains: () => false });
    help.press("Escape");
    expect(help.closeDialog).toHaveBeenCalledOnce();
    expect(hook.setOpen).toHaveBeenCalledExactlyOnceWith(false);
    expect(hook.trigger.focus).not.toHaveBeenCalled();
    help.unmount();
  });
});

describe("an open help note and keyboard focus", () => {
  it("closes when focus moves to another control, because the note would cover it", () => {
    const help = mountHelp();
    help.focusMovesTo({ name: "the next control on the page" });
    expect(hook.setOpen).toHaveBeenCalledExactlyOnceWith(false);
    // Focus is where the person moved it: closing never pulls it back.
    expect(hook.trigger.focus).not.toHaveBeenCalled();
    help.unmount();
  });

  it("stays open while focus is on its own button, and stops listening once closed", () => {
    const help = mountHelp();
    help.focusMovesTo(hook.trigger);
    expect(hook.setOpen).not.toHaveBeenCalled();
    help.unmount();
    help.focusMovesTo({ name: "anything" });
    expect(hook.setOpen).not.toHaveBeenCalled();
  });
});
