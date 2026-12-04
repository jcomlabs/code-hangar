import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { isProjectListOpeningError } from "../projectListOpening";

describe("a check that met the project list still opening runs again by itself", () => {
  it("recognises the backend's not-ready answer in either shape", () => {
    const message = "Code Hangar is still opening your project list. Try again in a moment.";
    expect(isProjectListOpeningError(new Error(message))).toBe(true);
    expect(isProjectListOpeningError(message)).toBe(true);
    expect(isProjectListOpeningError(new Error("The recovery folder can't be read."))).toBe(false);
    expect(isProjectListOpeningError(undefined)).toBe(false);
  });

  it("the permanent-delete check schedules its own retry instead of waiting for Refresh", () => {
    // Live walk 19 Nov: the running-tasks panel kept "still opening your project list"
    // minutes after the list was open, until someone pressed Refresh in Recovery.
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toMatch(/isProjectListOpeningError\(error\) && finalRemoveRechecks\.current < FINAL_REMOVE_MAX_RECHECKS/);
    expect(app).toMatch(/setFinalRemoveRecheck\(\(tick\) => tick \+ 1\)/);
    expect(app).toMatch(/\}, \[finalRemoveRecheck, refreshFinalRemovePreview\]\);/);
  });

  it("starts the folder watcher when the live catalog opens, including when cached projects appeared first", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    const poll = app.indexOf("void refreshWatcherStatus().catch");
    expect(poll).toBeGreaterThan(0);
    const effect = app.slice(app.lastIndexOf("useEffect(() => {", poll), app.indexOf("const revealPreview", poll));
    expect(effect).toMatch(/useEffect\(\(\) => \{\s*if \(!inventoryReady\) return;/);
    expect(effect).toMatch(/\}, \[[^\]]*\binventoryReady\b[^\]]*\]\);/);
  });
});
