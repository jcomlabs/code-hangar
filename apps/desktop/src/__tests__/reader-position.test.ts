import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { attachReaderPosition, clampReaderPosition, createReaderPositionStore, readerPositionKey } from "../views/project-center/readerPosition";

function surfaceFixture(key: string) {
  const listeners = new Map<string, Set<() => void>>();
  let nextFrame = 0;
  const pending = new Map<number, FrameRequestCallback>();
  const surface = {
    dataset: { readerPositionKey: key }, scrollTop: 0, scrollLeft: 0,
    scrollHeight: 5_000, scrollWidth: 3_000, clientHeight: 500, clientWidth: 600,
    focus: vi.fn(() => { throw new Error("Restoring reading position must not move focus"); }),
    addEventListener(type: string, listener: () => void) { if (!listeners.has(type)) listeners.set(type, new Set()); listeners.get(type)!.add(listener); },
    removeEventListener(type: string, listener: () => void) { listeners.get(type)?.delete(listener); }
  };
  const frames = { request: (callback: FrameRequestCallback) => { pending.set(++nextFrame, callback); return nextFrame; }, cancel: (id: number) => { pending.delete(id); } };
  const flush = () => { const callbacks = [...pending.values()]; pending.clear(); callbacks.forEach((callback) => callback(0)); };
  const emit = (type: string) => { [...(listeners.get(type) ?? [])].forEach((listener) => listener()); };
  return { surface, dom: surface as unknown as HTMLElement, frames, flush, emit, listeners };
}

describe("session-only reader positions", () => {
  it("preserves the Window receiver required by native animation-frame methods", () => {
    const fixture = surfaceFixture("A");
    const browserWindow = {
      requestAnimationFrame: vi.fn(function (this: unknown, callback: FrameRequestCallback) {
        if (this !== browserWindow) throw new TypeError("Illegal invocation");
        callback(0);
        return 17;
      }),
      cancelAnimationFrame: vi.fn(function (this: unknown, id: number) {
        if (this !== browserWindow) throw new TypeError("Illegal invocation");
        expect(id).toBe(17);
      })
    };
    vi.stubGlobal("window", browserWindow);
    try {
      const dispose = attachReaderPosition(fixture.dom, "A", () => false, createReaderPositionStore());
      dispose();
      expect(browserWindow.requestAnimationFrame).toHaveBeenCalledOnce();
      expect(browserWindow.cancelAnimationFrame).toHaveBeenCalledOnce();
    } finally {
      vi.unstubAllGlobals();
    }
  });
  it("makes only ready reading content keyboard-focusable without trapping keys or changing focus on restore", () => {
    const view = readFileSync(new URL("../views/ProjectCenterView.tsx", import.meta.url), "utf8") as string;
    const position = readFileSync(new URL("../views/project-center/readerPosition.ts", import.meta.url), "utf8") as string;
    expect(view).toContain('tabIndex={readerFindEnabled ? 0 : undefined}');
    expect(view).toContain('role={readerFindEnabled ? "region" : undefined}');
    expect(view).toContain('`Document content: ${preview?.displayName}`');
    expect(position).not.toMatch(/\.focus\(|preventDefault\(|stopPropagation\(/);
    expect(position).not.toMatch(/localStorage|sessionStorage|indexedDB|api\./);
  });
  it("keys exact project/file/mode only after the matching ready preview arrives", () => {
    const preview = { projectId: 1, nodeId: 2, mode: "rendered" as const, state: "ready" as const };
    expect(readerPositionKey(preview, "rendered", true)).toBe("1:2:rendered");
    expect(readerPositionKey({ ...preview, projectId: 3 }, "rendered", true)).toBe("3:2:rendered");
    expect(readerPositionKey(preview, "source", true)).toBeNull();
    expect(readerPositionKey({ ...preview, mode: "source" }, "source", true)).toBe("1:2:source");
    expect(readerPositionKey(preview, "edit", true)).toBeNull();
    expect(readerPositionKey(preview, "rendered", false)).toBeNull();
    expect(readerPositionKey({ ...preview, state: "blocked" }, "rendered", true)).toBeNull();
    expect(readerPositionKey(null, "rendered", true)).toBeNull();
  });

  it("keeps a bounded LRU of numeric offsets without retaining caller-owned objects", () => {
    const store = createReaderPositionStore(2);
    const position = { top: 750, left: 40 };
    store.set("A:source", position);
    position.top = 0;
    store.set("A:rendered", { top: 350, left: 0 });
    expect(store.get("A:source")).toEqual({ top: 750, left: 40 });
    const copy = store.get("A:source")!;
    copy.top = 99;
    store.set("B:source", { top: 500, left: 80 });
    expect(store.get("A:rendered")).toBeUndefined();
    expect(store.get("A:source")).toEqual({ top: 750, left: 40 });
    store.set("invalid", { top: NaN, left: Infinity });
    expect(store.get("invalid")).toBeUndefined();
    store.clear();
    expect(store.get("A:source")).toBeUndefined();
  });

  it("restores vertical/horizontal Source separately from rendered and defaults a new file to the top", () => {
    const store = createReaderPositionStore();
    const fixture = surfaceFixture("A:source");
    let dispose = attachReaderPosition(fixture.dom, "A:source", () => false, store, fixture.frames);
    fixture.flush();
    fixture.surface.scrollTop = 1200;
    fixture.surface.scrollLeft = 850;
    fixture.emit("scroll");
    fixture.surface.dataset.readerPositionKey = "A:rendered";
    dispose();
    dispose = attachReaderPosition(fixture.dom, "A:rendered", () => false, store, fixture.frames);
    fixture.flush();
    expect(fixture.surface.scrollTop).toBe(0);
    expect(fixture.surface.scrollLeft).toBe(0);
    fixture.surface.scrollTop = 420;
    fixture.emit("scroll");
    fixture.surface.dataset.readerPositionKey = "B:source";
    dispose();
    dispose = attachReaderPosition(fixture.dom, "B:source", () => false, store, fixture.frames);
    fixture.flush();
    expect(fixture.surface.scrollTop).toBe(0);
    fixture.surface.dataset.readerPositionKey = "A:source";
    dispose();
    dispose = attachReaderPosition(fixture.dom, "A:source", () => false, store, fixture.frames);
    fixture.flush();
    expect(fixture.surface.scrollTop).toBe(1200);
    expect(fixture.surface.scrollLeft).toBe(850);
    expect(store.get("A:rendered")).toEqual({ top: 420, left: 0 });
    expect(fixture.surface.focus).not.toHaveBeenCalled();
    dispose();
  });

  it("does not save a short new document's clamp into the old file or replay its queued frame", () => {
    const store = createReaderPositionStore();
    store.set("A", { top: 1000, left: 20 });
    const fixture = surfaceFixture("A");
    const dispose = attachReaderPosition(fixture.dom, "A", () => false, store, fixture.frames);
    fixture.surface.scrollTop = 0;
    fixture.emit("scroll"); // DOM/layout changed before the restore frame.
    expect(store.get("A")?.top).toBe(1000);
    fixture.surface.dataset.readerPositionKey = "B";
    fixture.flush();
    fixture.emit("scroll");
    expect(store.get("A")?.top).toBe(1000);
    expect(fixture.surface.scrollTop).toBe(0);
    dispose();
    expect([...fixture.listeners.values()].every((set) => set.size === 0)).toBe(true);
  });

  it.each(["wheel", "pointerdown", "touchstart", "keydown", "fragment"])("yields to %s instead of overriding explicit navigation", (input) => {
    const store = createReaderPositionStore();
    store.set("A", { top: 800, left: 0 });
    const fixture = surfaceFixture("A");
    const dispose = attachReaderPosition(fixture.dom, "A", () => input === "fragment", store, fixture.frames);
    if (input !== "fragment") fixture.emit(input);
    fixture.surface.scrollTop = 1500;
    fixture.flush();
    expect(fixture.surface.scrollTop).toBe(1500);
    expect(store.get("A")?.top).toBe(1500);
    dispose();
  });

  it("clamps a saved position to changed content/window bounds and cancels an unmounted restore", () => {
    expect(clampReaderPosition({ top: 3000, left: 600 }, { scrollHeight: 800, clientHeight: 500, scrollWidth: 200, clientWidth: 600 })).toEqual({ top: 300, left: 0 });
    const fixture = surfaceFixture("A");
    const store = createReaderPositionStore();
    store.set("A", { top: 1000, left: 10 });
    const dispose = attachReaderPosition(fixture.dom, "A", () => false, store, fixture.frames);
    dispose();
    fixture.flush();
    expect(fixture.surface.scrollTop).toBe(0);
    expect(store.get("A")?.top).toBe(1000);
  });
});
