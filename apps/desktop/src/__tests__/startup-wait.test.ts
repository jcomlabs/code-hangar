// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { STARTUP_LONG_WAIT_DETAIL, STARTUP_LONG_WAIT_MS, startupWaitDetail } from "../startupWait";

describe("start-up wait text", () => {
  it("keeps the backend's message during a normal start", () => {
    expect(startupWaitDetail("Opening your project list…", 1_200)).toBe("Opening your project list…");
  });

  it("says why after a long wait on a generic message", () => {
    expect(startupWaitDetail("Opening your project list…", STARTUP_LONG_WAIT_MS)).toBe(STARTUP_LONG_WAIT_DETAIL);
    expect(startupWaitDetail("Finishing a bounded project-list update…", 55_000)).toBe(STARTUP_LONG_WAIT_DETAIL);
    expect(startupWaitDetail(undefined, 30_000)).toBe(STARTUP_LONG_WAIT_DETAIL);
  });

  it("never hides a specific message, however long the wait", () => {
    const specific = "Waiting for the other Code Hangar to close…";
    expect(startupWaitDetail(specific, 120_000)).toBe(specific);
  });

  it("is what the start-up loop shows", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(app).toContain("detail: startupWaitDetail(backendStatus.message, backendStatus.elapsedMs)");
  });
});
