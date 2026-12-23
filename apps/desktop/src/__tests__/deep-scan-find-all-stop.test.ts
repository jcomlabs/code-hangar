// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import {
  DEEP_SCAN_STOPPED_NOTHING_ADDED,
  deepScanStoppedWhileAddingNote,
  deepScanStoppingNote,
  deepScanTerminalPresentation
} from "../deepScanState";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const api = readFileSync(new URL("../api.ts", import.meta.url), "utf8") as string;
const mainRs = readFileSync(new URL("../../src-tauri/src/main.rs", import.meta.url), "utf8") as string;

describe("stopping Find all my projects says what really happened", () => {
  it("ends a stop before anything was added as stopped, with Start again", () => {
    expect(deepScanTerminalPresentation("done", "stopped")).toMatchObject({
      terminal: true,
      title: "You stopped Find all my projects",
      action: "retry",
      actionLabel: "Start again",
      readoutLabel: "Stopped"
    });
    expect(DEEP_SCAN_STOPPED_NOTHING_ADDED).toBe("Stopped. Nothing was added.");
  });

  it("names the projects that stay when Stop came while adding", () => {
    expect(deepScanStoppedWhileAddingNote(0)).toBe(DEEP_SCAN_STOPPED_NOTHING_ADDED);
    expect(deepScanStoppedWhileAddingNote(1)).toContain("Stopped. 1 project added so far was kept");
    expect(deepScanStoppedWhileAddingNote(4)).toContain("Stopped. 4 projects added so far were kept");
    expect(deepScanStoppedWhileAddingNote(4)).toContain("Scan them now");
    // Projects added before Stop keep the existing "not scanned yet" end card and its retry.
    expect(app).toContain('outcome: addedCount > 0 ? "inventory-not-started" : "stopped",');
  });

  it("says where it stops while it gets there", () => {
    expect(deepScanStoppingNote("scanning")).toBe("Stopping…");
    expect(deepScanStoppingNote("registering")).toBe("Stopping after the project being added now…");
  });

  it("drops a stopped reading instead of showing or adding any of it", () => {
    expect(app).toContain("if (result === null || deepScanStopRef.current) {");
    // Adding stops between projects, so each one is added whole or not at all.
    expect(app).toContain("// Stop takes effect between projects: each one is added whole or not at all.\n        if (shouldStop()) {");
    // A scan that starts after Stop is stopped as soon as it exists.
    expect(app).toContain("if (jobId && deepScanStopRef.current) void cancelScanRef.current(jobId);");
    expect(app).toContain("if (deepScanStopRef.current) void cancelScanRef.current(attempt.status.jobId);");
  });

  it("reaches the backend's Stop through its own command, in every edition", () => {
    expect(api).toContain('call<boolean>("project_discovery_cancel"');
    expect(api).toContain("sessionInventoryOnly: false, cancellable: true");
    expect(mainRs.match(/project_discovery_step,\s+project_discovery_cancel,/g)).toHaveLength(3);
  });

  it("forgets what a stopped Find all found, so adding it asks Windows again", () => {
    expect(api).toContain('call<void>("project_discovery_forget_found"');
    expect(app.match(/void api\.projectDiscoveryForgetFound\(\)/g)).toHaveLength(2);
    expect(mainRs.match(/project_discovery_cancel,\s+project_discovery_forget_found,/g)).toHaveLength(3);
    // Only the person's own runs vouch; background refreshes never do.
    expect(mainRs).toContain("Background refreshes vouch for nothing");
    expect(mainRs).toContain("!hangar_api::discovered_folder_needs_question(app_state, &candidate.path)");
  });
});
