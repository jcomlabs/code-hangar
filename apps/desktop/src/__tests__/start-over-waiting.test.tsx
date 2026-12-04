// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { api } from "../api";
import { rememberStartOverNotice, startOverMoment, takeStartOverNotice } from "../settingsActions";
import {
  START_OVER_CANCEL_HELP,
  START_OVER_RESTART_HELP,
  START_OVER_WAITING_DETAIL,
  StartOverWaitingCard,
  StartOverWaitingNotice,
  startOverCancelMessage,
  startOverWaitingChoice
} from "../views/StartOverWaitingCard";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const apiSource = readFileSync(new URL("../api.ts", import.meta.url), "utf8") as string;
const settings = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8") as string;
const card = readFileSync(new URL("../views/StartOverWaitingCard.tsx", import.meta.url), "utf8") as string;
const mainRs = readFileSync(new URL("../../src-tauri/src/main.rs", import.meta.url), "utf8") as string;

function noticeHtml(keepRecovery: boolean | null, busy: "cancel" | "restart" | null = null) {
  return renderToStaticMarkup(createElement(StartOverWaitingNotice, {
    keepRecovery,
    busy,
    onCancel: () => undefined,
    onRestart: () => undefined
  }));
}

describe("Start over waiting for a restart", () => {
  it("offers Restart Code Hangar and Cancel start over, each with hover help", () => {
    const html = noticeHtml(true);
    expect(html).toContain("Start over is waiting");
    expect(html).toContain(START_OVER_WAITING_DETAIL.replaceAll("'", "&#x27;"));
    expect(html).toContain(">Restart Code Hangar</button>");
    expect(html).toContain(">Cancel start over</button>");
    const buttons = html.match(/<button\b[^>]*>/g) ?? [];
    expect(buttons).toHaveLength(2);
    for (const tag of buttons) {
      const help = /data-help="([^"]*)"/.exec(tag)?.[1] ?? "";
      expect(help.length, tag).toBeGreaterThanOrEqual(20);
    }
    const wrapperHelp = /class="start-over-waiting"[^>]*data-help="([^"]*)"/.exec(html)?.[1] ?? "";
    expect(wrapperHelp.length).toBeGreaterThanOrEqual(20);
    expect(html).not.toMatch(/Reset all|unregister|inventory|sentinel|sidecar|database/i);
  });

  it("repeats the choice that is waiting, and says nothing when the request can't be read", () => {
    expect(startOverWaitingChoice(true)).toBe("You chose Keep Recovery.");
    expect(startOverWaitingChoice(false)).toBe("You chose Erase Recovery too.");
    expect(startOverWaitingChoice(null)).toBeNull();
    expect(noticeHtml(false)).toContain("You chose Erase Recovery too.");
    expect(noticeHtml(null)).not.toContain("You chose");
  });

  it("says cancelling erases nothing, and never promises more", () => {
    expect(START_OVER_CANCEL_HELP).toContain("Nothing is erased");
    expect(START_OVER_RESTART_HELP).toContain("Close any other program");
    expect(startOverCancelMessage({ cancelled: true, keptRecovery: true, recoveryCopyRemoved: true }))
      .toBe("Start over cancelled. Nothing was erased, and your projects, settings and Recovery stay as they are.");
    expect(startOverCancelMessage({ cancelled: false, keptRecovery: false, recoveryCopyRemoved: false }))
      .toBe("No start over was waiting, so nothing changed.");
  });

  it("locks both buttons while one of them runs", () => {
    const cancelling = noticeHtml(true, "cancel");
    expect(cancelling).toContain(">Cancelling…</button>");
    expect(cancelling.match(/<button\b[^>]*disabled=""/g)).toHaveLength(2);
    const restarting = noticeHtml(true, "restart");
    expect(restarting).toContain(">Restarting…</button>");
  });

  it("shows nothing until the backend says a start over is waiting", () => {
    // Static render: the status has not been asked for yet.
    expect(renderToStaticMarkup(createElement(StartOverWaitingCard, {}))).toBe("");
  });
});

describe("Cancel start over: the frontend side of the contract", () => {
  it("asks the backend with the commands main.rs registers", () => {
    expect(apiSource).toContain('optionalCommand<StartOverStatus>("start_over_status", undefined, async () => ({ waiting: false, keepRecovery: null }))');
    expect(apiSource).toContain('optionalCommand<StartOverCancelResult>("cancel_start_over", undefined, async () => ({ cancelled: false, keptRecovery: false, recoveryCopyRemoved: false }))');
    expect(mainRs).toContain("fn start_over_status(");
    expect(mainRs).toContain("async fn cancel_start_over(");
    // Registered in every edition's handler list.
    expect(mainRs.match(/^\s+start_over_status,$/gm)).toHaveLength(3);
    expect(mainRs.match(/^\s+cancel_start_over,$/gm)).toHaveLength(3);
  });

  it("never has a start over waiting in the browser fixture", async () => {
    await expect(api.startOverStatus()).resolves.toEqual({ waiting: false, keepRecovery: null });
    await expect(api.cancelStartOver()).resolves.toEqual({ cancelled: false, keptRecovery: false, recoveryCopyRemoved: false });
  });

  it("lives on Settings › Project folders, inside the Start over card, and reloads the list after a cancel", () => {
    const cardStart = settings.indexOf('className="dashboard-card settings-reset-card settings-start-over-card"');
    const waiting = settings.indexOf("<StartOverWaitingCard onCancelled={onStartOverCancelled} />");
    const startOverButton = settings.indexOf("Start over…", cardStart);
    expect(cardStart).toBeGreaterThanOrEqual(0);
    expect(waiting).toBeGreaterThan(cardStart);
    expect(startOverButton).toBeGreaterThan(waiting);
    expect(app).toContain("onStartOverCancelled={(message) => { setStatusText(message); void loadProjectsLite(); }}");
    expect(settings).toContain("onStartOverCancelled?: (message: string) => void;");
    // A failed cancel shows the backend's own reason (it says nothing changed).
    expect(card).toContain("setMessage(error instanceof Error ? error.message : String(error));");
  });

  it("forgets the remembered start over choice after a cancel, so the next launch says nothing", () => {
    // Start over remembers its choice before it tries to restart. When the
    // restart fails and the person cancels, nothing was erased.
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => void values.set(key, value),
      removeItem: (key: string) => void values.delete(key)
    } as unknown as Storage;
    rememberStartOverNotice("kept-recovery", storage);
    expect(card).toContain("if (result.cancelled) takeStartOverNotice();");
    // What the card's cancel does to the stored choice:
    expect(takeStartOverNotice(storage)).toBe("kept-recovery");
    // The next normal launch: the backend reports nothing, and nothing is remembered.
    expect(startOverMoment(null, takeStartOverNotice(storage))).toBeNull();
    // The status bar no longer says the restart is still needed.
    expect(card).toContain("onCancelled?.(done);");
    expect(card.indexOf("takeStartOverNotice();")).toBeLessThan(card.indexOf("onCancelled?.(done);"));
  });
});
