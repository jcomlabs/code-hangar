import { isValidElement, type ReactElement, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DecisionProviderSettings, JEV_SAVED_PULSE, JevSavedPulse, type SecondOpinionConfig } from "../views/DecisionProviderSettings";
import { requestAiSetup } from "../aiTasks";

// Drive the component's own controls without a DOM or Tauri. The fixture remembers hook
// state between renders and runs the component's effects when their dependencies change.
const fixture = vi.hoisted(() => ({
  slots: [] as unknown[], cursor: 0, effects: [] as (() => void)[], cleanups: [] as (() => void)[],
  ipc: vi.fn<(command: string, args?: Record<string, unknown>) => Promise<unknown>>()
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: fixture.ipc }));
vi.mock("react", async (original) => ({
  ...await original<typeof import("react")>(),
  useState: <T,>(initial: T | (() => T)) => {
    const id = fixture.cursor++;
    if (!(id in fixture.slots)) fixture.slots[id] = typeof initial === "function" ? (initial as () => T)() : initial;
    return [fixture.slots[id], (next: T | ((old: T) => T)) => {
      fixture.slots[id] = typeof next === "function" ? (next as (old: T) => T)(fixture.slots[id] as T) : next;
    }];
  },
  useRef: (initial: unknown) => { const id = fixture.cursor++; return fixture.slots[id] ?? (fixture.slots[id] = { current: initial }); },
  useId: () => "jev-test-radios",
  useEffect: (effect: () => void | (() => void), deps: unknown[]) => {
    const id = fixture.cursor++;
    const prev = fixture.slots[id] as unknown[] | undefined;
    if (!prev || prev.some((value, index) => !Object.is(value, deps[index]))) {
      fixture.slots[id] = deps;
      fixture.effects.push(() => {
        fixture.cleanups[id]?.();
        const cleanup = effect();
        fixture.cleanups[id] = cleanup ?? (() => undefined);
      });
    }
  }
}));

type Control = ReactElement<{
  children?: ReactNode; value?: string; placeholder?: string; type?: string; disabled?: boolean;
  label?: string; checked?: boolean;
  ref?: (section: unknown) => void;
  onChange?: (event: { target: { value: string } }) => void;
  onClick?: () => void;
}>;
function elements(node: ReactNode): Control[] {
  if (Array.isArray(node)) return node.flatMap(elements);
  if (!isValidElement<Control["props"]>(node)) return [];
  return [node, ...elements(node.props.children)];
}
function content(node: ReactNode): string {
  if (Array.isArray(node)) return node.map(content).join("");
  if (isValidElement<Control["props"]>(node)) return content(node.props.children);
  return typeof node === "string" || typeof node === "number" ? String(node) : "";
}

let stored: SecondOpinionConfig;
let generalMode: string;
let present: Set<string>;
let fail: (command: string, args?: Record<string, unknown>) => boolean;
let offerStorage: Map<string, string>;
beforeEach(() => {
  fixture.cursor = 0;
  fixture.slots.length = fixture.cleanups.length = fixture.effects.length = 0;
  fixture.ipc.mockReset();
  stored = { source: "off", jev: null };
  generalMode = "local";
  present = new Set();
  fail = () => false;
  offerStorage = new Map();
  vi.stubGlobal("window", Object.assign(new EventTarget(), {
    setTimeout, clearTimeout,
    localStorage: {
      getItem: (key: string) => offerStorage.get(key) ?? null,
      setItem: (key: string, value: string) => offerStorage.set(key, value),
      removeItem: (key: string) => offerStorage.delete(key)
    }
  }));
  vi.stubGlobal("requestAnimationFrame", (cb: () => void) => setTimeout(cb, 0));
  vi.stubGlobal("cancelAnimationFrame", clearTimeout);
  fixture.ipc.mockImplementation(async (command, args) => {
    if (fail(command, args)) throw new Error("fixture failure");
    switch (command) {
      case "decision_provider_get": return stored;
      case "decision_provider_key_status": return present.has(String(args?.slot));
      case "ai_provider_get": return { mode: generalMode, baseUrl: "http://localhost:1234" };
      case "decision_provider_set": stored = args?.config as SecondOpinionConfig; return;
      case "decision_provider_key_set": present.add(String(args?.slot)); return;
      case "decision_provider_key_clear": present.delete(String(args?.slot)); return;
      default: throw new Error(`Unexpected fixture command ${command}`);
    }
  });
});
afterEach(() => { fixture.cleanups.forEach((fn) => fn?.()); vi.unstubAllGlobals(); });

function render() {
  fixture.cursor = 0;
  const tree = DecisionProviderSettings();
  const all = elements(tree);
  const section = all.find((n) => n.type === "section");
  section?.props.ref?.({ isConnected: true, focus() {}, scrollIntoView() {} });
  fixture.effects.splice(0).forEach((effect) => effect());
  const button = (label: string) => all.find((n) => n.type === "button" && n.props.children === label);
  const input = (value: string) => all.find((n) => n.type === "input" && n.props.value === value);
  const key = all.find((n) => n.type === "input" && n.props.type === "password");
  const select = all.find((n) => n.type === "select")!;
  return { text: content(tree), all, button, key, select,
    choose: (who: string) => select.props.onChange!({ target: { value: who } }),
    place: (value: string) => input(value)!.props.onChange!({ target: { value } }),
    typeKey: (value: string) => key!.props.onChange!({ target: { value } }),
    click: (label: string) => { const el = button(label)!; expect(el.props.disabled).toBeFalsy(); el.props.onClick!(); }
  };
}
async function settle() {
  await new Promise((resolve) => setTimeout(resolve, 0));
  return render();
}
const writes = () => fixture.ipc.mock.calls.filter(([cmd]) => cmd === "decision_provider_set" || cmd === "decision_provider_key_set");

describe("Second opinion settings", () => {
  it("starts with one question, and reveals only the selected entry's controls without saving anything", async () => {
    expect(render().select.props.disabled).toBe(true);
    const off = await settle();
    expect(off.select.props.disabled).toBe(false);
    expect(off.select.props.value).toBe("off");
    expect(off.text).toContain("Who answers?");
    expect(off.text).not.toContain("Where Jev runs");
    expect(off.text).not.toContain("General AI sends");
    off.choose("jev");
    const jev = render();
    for (const label of ["Where Jev runs", "TypeSafe", "OpenRouter", "Another address"]) expect(jev.text).toContain(label);
    expect(jev.key).toBeUndefined();
    expect(jev.button("Save default")?.props.disabled).toBe(true);
    jev.place("typesafe");
    expect(render().key?.props.placeholder).toBe("Paste your TypeSafe key");
    expect(render().button("Save default")?.props.disabled).toBe(true);
    render().choose("general");
    expect(render().key).toBeUndefined();
    expect(render().text).toContain("General AI sends");
    expect(render().text).not.toContain("Where Jev runs");
    expect(writes()).toEqual([]);
    expect(stored.source).toBe("off");
  });

  it("saves the connection, then the key, then the Jev default in a single user action", async () => {
    render(); (await settle()).choose("jev"); render().place("openrouter"); render().typeKey("mock-router-key");
    render().click("Save default"); const saved = await settle();
    const jev = { runsAt: "openrouter" };
    expect(writes()).toEqual([
      ["decision_provider_set", { config: { source: "off", jev }, key: "mock-router-key" }],
      ["decision_provider_key_set", { slot: "jev_openrouter", key: "mock-router-key" }],
      ["decision_provider_set", { config: { source: "jev", jev }, key: null }]
    ]);
    expect(saved.select.props.value).toBe("jev");
    expect(saved.key?.props.value).toBe("");
    expect(saved.key?.props.placeholder).toContain("is saved");
    expect(saved.text).toContain("Second opinion asks Jev");
    expect(saved.button("Save connection only")).toBeUndefined();
    expect(saved.button("Save Jev settings")).toBeDefined();
    expect(elements(JevSavedPulse({ nonce: 17 })).some((el) => el.props.label === JEV_SAVED_PULSE)).toBe(true);
    expect(elements(JevSavedPulse({ nonce: null })).some((el) => el.props.label === JEV_SAVED_PULSE)).toBe(false);
  });

  it("reuses saved keys and keeps the Jev connection and other keys when switching to General AI or Off", async () => {
    stored = { source: "off", jev: { runsAt: "typesafe" } };
    present = new Set(["jev", "jev_openrouter"]);
    render(); (await settle()).choose("jev");
    expect(render().key?.props.placeholder).toBe("A TypeSafe key is saved");
    render().click("Save default"); await settle();
    for (const next of ["general", "off"]) {
      render().choose(next); render().click("Save default"); await settle();
      expect(stored.source).toBe(next);
      expect(stored.jev?.runsAt).toBe("typesafe");
      expect(render().key).toBeUndefined();
    }
    expect(writes()).toHaveLength(3);
    expect(writes().every(([, args]) => args?.key === null)).toBe(true);
    expect([...present]).toEqual(["jev", "jev_openrouter"]);
  });

  it.each(["off", "general"] as const)("can save only the Jev connection and returns to the saved %s choice", async (source) => {
    stored = { source, jev: null };
    present.add("jev");
    render(); (await settle()).choose("jev"); render().place("typesafe"); render().click("Save connection only");
    const done = await settle();
    expect(stored).toEqual({ source, jev: { runsAt: "typesafe" } });
    expect(done.select.props.value).toBe(source);
    expect(done.text).toContain(source === "off" ? "Second opinion is still off" : "General AI is still the default");
    expect(done.key).toBeUndefined();
    expect(writes()).toHaveLength(1);
  });

  it("can prepare a fixed connection without a key, but cannot make it the default yet", async () => {
    render(); (await settle()).choose("jev"); render().place("openrouter");
    expect(render().button("Save default")?.props.disabled).toBe(true);
    render().click("Save connection only"); const done = await settle();
    expect(done.select.props.value).toBe("off");
    expect(stored).toEqual({ source: "off", jev: { runsAt: "openrouter" } });
    expect([...present]).toEqual([]);
    expect(writes()).toHaveLength(1);
  });

  it("discards an unsaved key and restores the saved Jev destination when the person saves General AI", async () => {
    stored = { source: "off", jev: { runsAt: "typesafe" } };
    render(); (await settle()).choose("jev"); render().place("openrouter"); render().typeKey("unused-synthetic-key");
    render().choose("general"); render().click("Save default"); (await settle()).choose("jev");
    expect(render().key?.props.placeholder).toBe("Paste your TypeSafe key");
    expect(render().key?.props.value).toBe("");
    expect(writes()).toHaveLength(1);
    expect(writes()[0][1]?.key).toBeNull();
  });

  it("rejects invalid settings before writing a key, and restores the prior connection on a failed key write", async () => {
    const previous = { source: "jev", jev: { runsAt: "typesafe", address: "", model: "" } } as const;
    stored = previous;
    present.add("jev");
    render(); (await settle()).place("openrouter"); render().typeKey("synthetic-retry");
    fail = (command) => command === "decision_provider_set";
    render().click("Save Jev settings"); await settle();
    expect(writes()).toHaveLength(1);
    expect(stored).toEqual(previous);
    fail = (command) => command === "decision_provider_key_set";
    render().click("Save Jev settings"); const retry = await settle();
    expect(writes().slice(1).map(([cmd]) => cmd)).toEqual(["decision_provider_set", "decision_provider_key_set", "decision_provider_set"]);
    expect(stored).toEqual(previous);
    expect(retry.key?.props.value).toBe("synthetic-retry");
    expect(retry.text).toContain("Your previous settings are still in use");
    expect([...present]).toEqual(["jev"]);
  });

  it("retries a failed default change using the connection and key already saved", async () => {
    render(); (await settle()).choose("jev"); render().place("typesafe"); render().typeKey("mock-typesafe-key");
    fail = (command, args) => command === "decision_provider_set" && (args?.config as SecondOpinionConfig).source === "jev";
    render().click("Save default"); const retry = await settle();
    expect(stored.source).toBe("off");
    expect(retry.text).toContain("Couldn't change the default");
    expect(retry.key?.props.value).toBe("");
    fail = () => false;
    render().click("Save default"); await settle();
    expect(stored.source).toBe("jev");
    expect(writes()).toHaveLength(4);
    expect(writes().filter(([command]) => command === "decision_provider_key_set")).toHaveLength(1);
  });

  it("opens Jev from its setup shortcut with an Off default, and keeps a general setup shortcut on Who answers", async () => {
    requestAiSetup("jev"); render(); const jev = await settle();
    expect(jev.select.props.value).toBe("jev");
    requestAiSetup("second-opinion"); const panel = await settle();
    expect(panel.select.props.value).toBe("off");
    expect(panel.key).toBeUndefined();
    expect(writes()).toEqual([]);
  });

  it("requires a configured General AI before selecting it as the default", async () => {
    generalMode = "off";
    render(); (await settle()).choose("general");
    expect(render().button("Set up General AI")).toBeDefined();
    expect(render().button("Save default")?.props.disabled).toBe(true);
    expect(writes()).toEqual([]);
  });
});
