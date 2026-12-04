// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement, isValidElement, type ReactElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));

import { api } from "../api";
import { MomentStack } from "../moments";
import {
  PendingShrinkLine,
  SHRINK_PENDING_CHANGED_EVENT,
  SHRINK_PENDING_LINE,
  SHRINK_PENDING_WITHDRAW_LABEL,
  SHRINK_PENDING_WITHDRAWN,
  SHRINK_SUGGESTION_ACCEPT_HELP,
  SHRINK_SUGGESTION_ACCEPT_LABEL,
  SHRINK_SUGGESTION_DISMISS_LABEL,
  SHRINK_SUGGESTION_QUESTION,
  SHRINK_SUGGESTION_REQUESTED,
  ShrinkSuggestionCard,
  aboutDataSize,
  shrinkSuggestionActions,
  shrinkSuggestionTitle,
  type ShrinkSuggestionDeps
} from "../shrinkSuggestion";

const MB = 1_048_576;
const GB = 1024 * MB;
const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const settings = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8") as string;

afterEach(() => {
  invokeMock.mockReset();
  vi.unstubAllGlobals();
});

type ButtonProps = { onClick: () => void; disabled?: boolean; children: ReactNode };

/** Every <button> in an element tree made of plain host elements. */
function buttonsIn(node: ReactNode): ButtonProps[] {
  if (Array.isArray(node)) return node.flatMap(buttonsIn);
  if (!isValidElement(node)) return [];
  const element = node as ReactElement<{ children?: ReactNode } & Partial<ButtonProps>>;
  const own = element.type === "button" ? [element.props as ButtonProps] : [];
  return [...own, ...buttonsIn(element.props.children)];
}

function deps(overrides: Partial<ShrinkSuggestionDeps> = {}) {
  const calls: string[] = [];
  const statuses: string[] = [];
  const busy: boolean[] = [];
  const all: ShrinkSuggestionDeps = {
    requestShrinkAtNextStart: async () => { calls.push("request"); },
    dismiss: async () => { calls.push("dismiss"); },
    close: () => { calls.push("close"); },
    setBusy: (value) => { busy.push(value); },
    setStatusText: (text) => { statuses.push(text); },
    errorLine: (error, action) => `Code Hangar couldn't ${action}: ${String(error)}`,
    ...overrides
  };
  return { all, calls, statuses, busy };
}

describe("the shrink suggestion's words", () => {
  it("names the unused space plainly, rounded after 'about'", () => {
    expect(aboutDataSize(1.8 * GB)).toBe("1.8 GB");
    expect(aboutDataSize(500 * MB)).toBe("500 MB");
    expect(aboutDataSize(1023.6 * MB)).toBe("1.0 GB");
    expect(aboutDataSize(1023.4 * MB)).toBe("1023 MB");
    expect(aboutDataSize(Number.NaN)).toBe("0 MB");
    expect(shrinkSuggestionTitle({ unusedBytes: 1.8 * GB, fileBytes: 4 * GB }))
      .toBe("Code Hangar's data file has about 1.8 GB it no longer uses.");
    expect(SHRINK_SUGGESTION_QUESTION).toBe("Shrink it the next time Code Hangar starts?");
  });

  it("says when the next start is: closing the window keeps Code Hangar in the tray", () => {
    const when = "after you choose Exit Code Hangar in the tray, or restart Windows";
    expect(SHRINK_SUGGESTION_REQUESTED).toBe(
      `Code Hangar shrinks its data file the next time it starts: ${when}. Nothing is removed, and your project files don't change.`
    );
    expect(SHRINK_SUGGESTION_ACCEPT_HELP).toContain(when);
    expect(SHRINK_SUGGESTION_ACCEPT_HELP).toContain("Settings › Shrink Code Hangar's data file");
    const html = renderToStaticMarkup(createElement(ShrinkSuggestionCard, {
      suggestion: { unusedBytes: 1.8 * GB, fileBytes: 4 * GB },
      busy: false,
      onShrink: () => undefined,
      onNotNow: () => undefined
    }));
    expect(html).toContain("Exit Code Hangar in the tray, or restart Windows");
  });

  it("shows one card with the question and two answers, above the moments", () => {
    const card = createElement(ShrinkSuggestionCard, {
      suggestion: { unusedBytes: 1.8 * GB, fileBytes: 4 * GB },
      busy: false,
      onShrink: () => undefined,
      onNotNow: () => undefined
    });
    const html = renderToStaticMarkup(createElement(MomentStack, {
      moments: [{ id: 1, title: "Added 2 projects" }],
      onDismiss: () => undefined,
      reduceMotion: true,
      pinned: card
    }));
    expect(html).toContain("about 1.8 GB it no longer uses.");
    expect(html).toContain("Shrink it the next time Code Hangar starts?");
    expect(html).toContain(`>${SHRINK_SUGGESTION_ACCEPT_LABEL}</button>`);
    expect(html).toContain(`>${SHRINK_SUGGESTION_DISMISS_LABEL}</button>`);
    expect(html.indexOf("shrink-suggestion-card")).toBeLessThan(html.indexOf("Added 2 projects"));
    // Never a promise that Code Hangar restarts now: the only restart it names is
    // the person's own Windows restart, as one of the two next starts.
    expect(html.replaceAll("restart Windows", "")).not.toMatch(/restart/i);
    expect(html).not.toMatch(/shrinks? (it )?now/i);
    expect(html.match(/shrink-suggestion-card/g)).toHaveLength(1);
  });
});

describe("the shrink suggestion's buttons", () => {
  it("wires 'Shrink at next start' and 'Not now' to their own handlers, and both wait while busy", () => {
    const onShrink = vi.fn();
    const onNotNow = vi.fn();
    const props = { suggestion: { unusedBytes: 900 * MB, fileBytes: 2 * GB }, onShrink, onNotNow };
    const idle = buttonsIn(ShrinkSuggestionCard({ ...props, busy: false }));
    expect(idle.map((button) => button.children)).toEqual([SHRINK_SUGGESTION_ACCEPT_LABEL, SHRINK_SUGGESTION_DISMISS_LABEL]);
    idle[0].onClick();
    expect(onShrink).toHaveBeenCalledTimes(1);
    expect(onNotNow).not.toHaveBeenCalled();
    idle[1].onClick();
    expect(onNotNow).toHaveBeenCalledTimes(1);
    expect(onShrink).toHaveBeenCalledTimes(1);
    const busy = buttonsIn(ShrinkSuggestionCard({ ...props, busy: true }));
    expect(busy.every((button) => button.disabled === true)).toBe(true);
  });

  it("'Shrink at next start' saves the at-next-start request only, then closes and says so", async () => {
    const run = deps();
    await shrinkSuggestionActions(run.all).shrink();
    expect(run.calls).toEqual(["request", "close"]);
    expect(run.statuses).toEqual([SHRINK_SUGGESTION_REQUESTED]);
    expect(run.busy).toEqual([true, false]);
  });

  it("a refused request (a scan running) keeps the card open and says why", async () => {
    const run = deps({
      requestShrinkAtNextStart: async () => { throw new Error("Stop the running scan first"); }
    });
    await shrinkSuggestionActions(run.all).shrink();
    expect(run.calls).toEqual([]);
    expect(run.statuses[0]).toContain("shrink Code Hangar's data file");
    expect(run.busy).toEqual([true, false]);
  });

  it("'Not now' closes and remembers the answer, never asking for a shrink", async () => {
    const run = deps();
    await shrinkSuggestionActions(run.all).notNow();
    expect(run.calls).toEqual(["close", "dismiss"]);
    expect(run.statuses).toEqual([]);
    const failing = deps({ dismiss: async () => { throw new Error("disk full"); } });
    await shrinkSuggestionActions(failing.all).notNow();
    expect(failing.calls).toEqual(["close"]);
    expect(failing.statuses[0]).toContain("save your answer");
  });
});

describe("the shrink suggestion in the app", () => {
  it("reaches the two backend commands in the desktop app", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "" } });
    invokeMock.mockResolvedValueOnce({ unusedBytes: 1.8 * GB, fileBytes: 4 * GB });
    invokeMock.mockResolvedValueOnce(undefined);
    invokeMock.mockResolvedValueOnce(undefined);
    expect(await api.dataFileShrinkSuggestion()).toEqual({ unusedBytes: 1.8 * GB, fileBytes: 4 * GB });
    await api.dataFileShrinkSuggestionDismiss();
    await api.compactDatabase();
    expect(invokeMock.mock.calls.map((call) => call[0])).toEqual([
      "data_file_shrink_suggestion",
      "data_file_shrink_suggestion_dismiss",
      "compact_database"
    ]);
  });

  it("never has a suggestion in the browser preview or a build without the command", async () => {
    // Browser preview: no data file, so no number to show.
    expect(await api.dataFileShrinkSuggestion()).toBeNull();
    expect(invokeMock).not.toHaveBeenCalled();
    // A desktop build without the command: no suggestion, not an error.
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "" } });
    invokeMock.mockRejectedValueOnce(new Error("Command data_file_shrink_suggestion not found"));
    expect(await api.dataFileShrinkSuggestion()).toBeNull();
  });

  it("App wires the button to the existing at-next-start request, without a restart", () => {
    const start = app.indexOf("const shrinkSuggestionButtons = useMemo(");
    expect(start).toBeGreaterThan(0);
    const wiring = app.slice(start, app.indexOf("}), []);", start));
    expect(wiring).toContain("requestShrinkAtNextStart: () => api.compactDatabase()");
    expect(wiring).toContain("dismiss: () => api.dataFileShrinkSuggestionDismiss()");
    expect(wiring).not.toContain("restartApp");
    // Asked once per launch, after the list is open and off the first paint, and
    // hidden while a guided tour covers the screen.
    expect(app).toMatch(/if \(!inventoryReady \|\| shrinkSuggestionCheckedRef\.current\) return;/);
    expect(app).toContain(".then(() => api.dataFileShrinkSuggestion())");
    expect(app).toContain("pinned={shrinkSuggestion && !tourActive ? (");
    // The confirmation names what the shrink costs before it says nothing is removed.
    expect(app).toContain("It needs free disk space about the size of the data file, and a lot of memory. With many projects this can take several minutes. Nothing is removed");
  });
});

describe("a shrink that waits for the next start", () => {
  it("is shown in Settings with when it happens, and 'Don't shrink' takes it back", () => {
    expect(SHRINK_PENDING_LINE).toBe(
      "Shrinks the next time Code Hangar starts: after you choose Exit Code Hangar in the tray, or restart Windows."
    );
    expect(SHRINK_PENDING_WITHDRAWN).toBe("Code Hangar won't shrink its data file at the next start. Nothing changed.");
    const onWithdraw = vi.fn();
    const html = renderToStaticMarkup(createElement(PendingShrinkLine, { busy: false, onWithdraw }));
    expect(html).toContain("Shrinks the next time Code Hangar starts");
    expect(html).toContain(">Don&#x27;t shrink</button>");
    const [button] = buttonsIn(PendingShrinkLine({ busy: false, onWithdraw }));
    expect(button.children).toBe(SHRINK_PENDING_WITHDRAW_LABEL);
    button.onClick();
    expect(onWithdraw).toHaveBeenCalledTimes(1);
    expect(buttonsIn(PendingShrinkLine({ busy: true, onWithdraw }))[0].disabled).toBe(true);
  });

  it("'Shrink at next start' tells an open Settings page, and Settings reads it again", async () => {
    const dispatched: string[] = [];
    vi.stubGlobal("window", { dispatchEvent: (event: Event) => { dispatched.push(event.type); return true; } });
    await shrinkSuggestionActions(deps().all).shrink();
    expect(dispatched).toEqual([SHRINK_PENDING_CHANGED_EVENT]);
    // A refused request changes nothing to show.
    dispatched.length = 0;
    await shrinkSuggestionActions(deps({ requestShrinkAtNextStart: async () => { throw new Error("busy"); } }).all).shrink();
    expect(dispatched).toEqual([]);
    expect(settings).toContain("window.addEventListener(SHRINK_PENDING_CHANGED_EVENT, load)");
    expect(settings).toContain("api.dataFileShrinkPending()");
    expect(settings).toContain("await api.dataFileShrinkWithdraw();");
    expect(settings).toContain("{shrinkPending ? <PendingShrinkLine");
  });

  it("reaches its two backend commands, and nothing waits in the browser preview", async () => {
    expect(await api.dataFileShrinkPending()).toBe(false);
    expect(invokeMock).not.toHaveBeenCalled();
    vi.stubGlobal("window", { __TAURI_INTERNALS__: {}, location: { search: "" } });
    invokeMock.mockResolvedValueOnce(true);
    invokeMock.mockResolvedValueOnce(undefined);
    expect(await api.dataFileShrinkPending()).toBe(true);
    await api.dataFileShrinkWithdraw();
    expect(invokeMock.mock.calls.map((call) => call[0])).toEqual([
      "data_file_shrink_pending",
      "data_file_shrink_withdraw"
    ]);
  });
});
