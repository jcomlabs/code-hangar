import { describe, expect, it } from "vitest";

import { inlineConfirmFocusTarget, inlineConfirmNeighbours, inlineConfirmTransition } from "../useInlineConfirmFocus";

// UI-7: inline delete confirmations must leave keyboard focus somewhere defined
// after both Cancel and the final button. Vitest runs without a DOM, so the
// decisions live in pure helpers and the hook's effect is a thin wrapper.

type Fake = { name: string; isConnected: boolean; disabled?: boolean; focus(): void };
const fake = (name: string, extra: Partial<Fake> = {}): Fake => ({ name, isConnected: true, focus: () => undefined, ...extra });

describe("where focus goes when an inline confirmation closes", () => {
  it("goes back to the button that opened it after Cancel", () => {
    const trigger = fake("trigger");
    expect(inlineConfirmFocusTarget("cancelled", trigger, [fake("status")])).toBe(trigger);
  });

  it("uses the first usable fallback when the opener is gone or off", () => {
    const status = fake("status");
    expect(inlineConfirmFocusTarget("cancelled", fake("trigger", { isConnected: false }), [status])?.name).toBe("status");
    expect(inlineConfirmFocusTarget("cancelled", fake("trigger", { disabled: true }), [status])?.name).toBe("status");
    expect(inlineConfirmFocusTarget("cancelled", null, [status])?.name).toBe("status");
  });

  it("goes to a fallback after the final button, even when the opener is still there", () => {
    expect(inlineConfirmFocusTarget("done", fake("trigger"), [fake("status")])?.name).toBe("status");
  });

  it("skips missing, disconnected and disabled fallbacks", () => {
    const target = inlineConfirmFocusTarget("done", undefined, [
      null,
      undefined,
      fake("gone", { isConnected: false }),
      fake("off", { disabled: true }),
      fake("textarea")
    ]);
    expect(target?.name).toBe("textarea");
  });

  it("returns nothing when nothing can take focus", () => {
    expect(inlineConfirmFocusTarget("done", fake("trigger"), [])).toBeNull();
    expect(inlineConfirmFocusTarget("cancelled", fake("trigger", { disabled: true }), [fake("off", { disabled: true })])).toBeNull();
  });
});

describe("when closing a confirmation moves focus", () => {
  it("moves it after Cancel, as a cancel", () => {
    expect(inlineConfirmTransition("delete", null, "delete", true)).toEqual({ how: "cancelled" });
  });

  it("moves it after the final button, as done", () => {
    expect(inlineConfirmTransition("delete", null, null, true)).toEqual({ how: "done" });
    // A cancel recorded for another confirmation doesn't count for this one.
    expect(inlineConfirmTransition("c-2", null, "c-1", true)).toEqual({ how: "done" });
  });

  it("doesn't move it when one confirmation switches to another", () => {
    expect(inlineConfirmTransition("c-1", "c-2", null, true)).toBeNull();
    expect(inlineConfirmTransition(null, "c-1", null, true)).toBeNull();
  });

  it("doesn't move it while focus is still somewhere real, such as a select the person changed", () => {
    expect(inlineConfirmTransition("delete", null, null, false)).toBeNull();
    expect(inlineConfirmTransition("delete", null, "delete", false)).toBeNull();
  });

  it("does nothing when nothing was open", () => {
    expect(inlineConfirmTransition(null, null, null, true)).toBeNull();
  });
});

describe("the rows to try after one is removed", () => {
  const order = ["a", "b", "c"];

  it("tries the next row, then the previous one, for a row in the middle", () => {
    expect(inlineConfirmNeighbours(order, "b")).toEqual(["c", "a"]);
  });

  it("tries only the next row for the first one", () => {
    expect(inlineConfirmNeighbours(order, "a")).toEqual(["b"]);
  });

  it("tries only the previous row for the last one", () => {
    expect(inlineConfirmNeighbours(order, "c")).toEqual(["b"]);
  });

  it("has no neighbours for the only row, or for a row already gone", () => {
    expect(inlineConfirmNeighbours(["a"], "a")).toEqual([]);
    // Why the neighbours are captured before removal: afterwards the key is not found.
    expect(inlineConfirmNeighbours(["a", "c"], "b")).toEqual([]);
  });
});
