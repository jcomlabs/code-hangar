// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { startOverMoment, startOverWelcome, startOverWelcomeStep, type StartOverWelcomeStep } from "../settingsActions";
import { AddProjectsDialog } from "../views/AddProjectsDialog";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

const done = { code: "start_over_done", tone: "info", title: "Code Hangar started over", detail: "Your project list was erased. Your project folders stay as they were." };

function dialogHtml(welcome: { title: string; detail: string } | null) {
  return renderToStaticMarkup(createElement(AddProjectsDialog, {
    welcome,
    onClose: () => undefined,
    onDeepScan: () => undefined,
    onSearchFolder: () => undefined,
    onInvestigate: () => undefined,
    includeLoose: false,
    onToggleLoose: () => undefined,
    includeAgents: false,
    onToggleAgents: () => undefined,
    installedApps: [],
    installedAppsLoading: false,
    installedAppsError: null,
    wslScan: false,
    wslPreferencePending: false,
    wslPreferenceError: null,
    onToggleWsl: () => undefined,
    deepScanRunning: false,
    actionsBusy: false
  }));
}

/** Plays the App effect over a sequence of states, as React would on each render. */
function play(states: Array<{ pending: boolean; dialogVisible: boolean; startupResolved: boolean; tourActive: boolean }>) {
  let shown = false;
  const steps: StartOverWelcomeStep[] = [];
  for (const state of states) {
    const step = startOverWelcomeStep({ ...state, shown });
    steps.push(step);
    if (step === "shown") shown = true;
    if (step === "clear") shown = false;
  }
  return steps;
}

describe("after Start over, one welcome instead of two windows", () => {
  it("folds a start over that worked into the Add projects welcome", () => {
    expect(startOverWelcome(startOverMoment(done, null))).toEqual({ title: done.title, detail: done.detail });
    const kept = { ...done, code: "start_over_recovery_kept", title: "Code Hangar started over and kept Recovery" };
    expect(startOverWelcome(startOverMoment(kept, "erased-recovery"))?.title).toBe("Code Hangar started over and kept Recovery");
    // A remembered request still needs a confirmed outcome.
    expect(startOverWelcome(startOverMoment(null, "kept-recovery"))).toBeNull();
  });

  it("never folds a notice that needs attention: it stays its own, with its cause", () => {
    const waiting = { code: "start_over_waiting", tone: "attention", title: "Start over hasn't happened yet", detail: "Restart Code Hangar.", technical: "os error 32" };
    expect(startOverWelcome(startOverMoment(waiting, "kept-recovery"))).toBeNull();
    expect(startOverWelcome(startOverMoment({ code: "start_over_not_done", tone: "attention", title: "Start over didn't happen", detail: "Nothing was erased." }, null))).toBeNull();
    expect(startOverWelcome(startOverMoment({ code: "start_over_recovery_not_restored", tone: "attention", title: "Recovery isn't back yet", detail: "Tries again." }, null))).toBeNull();
    expect(startOverWelcome(null)).toBeNull();
  });

  it("shows the welcome once when startup opened Add projects before the notice arrived", () => {
    expect(play([
      // Startup already opened Add projects; the notice is not here yet.
      { pending: false, dialogVisible: true, startupResolved: true, tourActive: false },
      // The notice arrives: the open dialog carries it.
      { pending: true, dialogVisible: true, startupResolved: true, tourActive: false },
      // The person closes the dialog: the welcome is said once and dropped.
      { pending: true, dialogVisible: false, startupResolved: true, tourActive: false },
      { pending: false, dialogVisible: false, startupResolved: true, tourActive: false }
    ])).toEqual(["wait", "shown", "clear", "wait"]);
  });

  it("opens Add projects with the welcome when the notice arrives before startup settles", () => {
    expect(play([
      { pending: true, dialogVisible: false, startupResolved: false, tourActive: false },
      { pending: true, dialogVisible: false, startupResolved: true, tourActive: false },
      { pending: true, dialogVisible: true, startupResolved: true, tourActive: false },
      { pending: true, dialogVisible: false, startupResolved: true, tourActive: false }
    ])).toEqual(["wait", "open", "shown", "clear"]);
  });

  it("waits for a guided tour, then opens the welcome", () => {
    expect(play([
      { pending: true, dialogVisible: false, startupResolved: true, tourActive: true },
      { pending: true, dialogVisible: false, startupResolved: true, tourActive: false }
    ])).toEqual(["wait", "open"]);
  });

  it("puts the start-over line at the top of Add projects, then the usual choices", () => {
    const html = dialogHtml({ title: done.title, detail: done.detail });
    expect(html).toContain("<strong>Code Hangar started over</strong>");
    expect(html).toContain(done.detail);
    expect(html.indexOf("Code Hangar started over")).toBeLessThan(html.indexOf("Find all my projects"));
    expect(html).toContain("Search a folder or drive");
    expect(html).toContain('aria-label="Add projects"');
    const plain = dialogHtml(null);
    expect(plain).toContain("<strong>Add projects</strong>");
    expect(plain).not.toContain("started over");
  });

  it("is wired in App: the folded welcome replaces the separate notice", () => {
    expect(app).toContain("const welcome = startOverWelcome(moment);");
    expect(app).toContain("if (welcome && !shellOpenHasPriorityRef.current) {");
    expect(app).toContain("setStartOverWelcomeNotice(welcome);");
    expect(app).toContain("welcome={startOverWelcomeNotice}");
    // The separate notice stays for everything else.
    expect(app).toContain("showMoment({ tone: moment.tone, title: moment.title, detail: moment.detail, action, durationMs: 20000 });");
  });
});
