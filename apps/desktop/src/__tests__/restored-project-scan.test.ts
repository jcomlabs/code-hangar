// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { restoredProjectScanNote, scanRestoredProjects } from "../restoredProjectScan";

// Native QA of build "b" 2026-09-24: after Recovery restored a whole project to its
// folder, the project came back on the list but read "Not scanned yet" until a
// manual Re-scan. The restore now starts the same scan adding a folder starts.
describe("scanning a project a restore put back on the list", () => {
  it("starts one scan for the re-added folders", async () => {
    const startScan = vi.fn(async (_rootIds: number[]) => undefined);
    const scan = await scanRestoredProjects([12, 12, 13], { isScanning: () => false, startScan });
    expect(scan).toBe("started");
    expect(startScan).toHaveBeenCalledExactlyOnceWith([12, 13]);
  });

  it("never starts a second scan for a folder a scan already covers", async () => {
    const startScan = vi.fn(async (_rootIds: number[]) => undefined);
    expect(await scanRestoredProjects([12], { isScanning: (id) => id === 12, startScan })).toBe("alreadyScanning");
    expect(startScan).not.toHaveBeenCalled();
    expect(await scanRestoredProjects([12, 13], { isScanning: (id) => id === 12, startScan })).toBe("started");
    expect(startScan).toHaveBeenCalledExactlyOnceWith([13]);
  });

  it("reports a scan that can't start in plain words and never throws", async () => {
    const scan = await scanRestoredProjects([12], {
      isScanning: () => false,
      startScan: async () => { throw new Error("Another scan is starting. Try again in a moment."); }
    });
    expect(scan).toEqual({ failed: "Another scan is starting" });
    expect(restoredProjectScanNote(scan)).toBe("Couldn't start its scan yet: Another scan is starting. Use Re-scan on the project.");
  });

  it("says what happens next, with the count agreeing", () => {
    expect(restoredProjectScanNote("started")).toBe("Code Hangar is scanning it now. Scanning only reads your files.");
    expect(restoredProjectScanNote("started", 2)).toBe("Code Hangar is scanning them now. Scanning only reads your files.");
    expect(restoredProjectScanNote("alreadyScanning")).toBe("It's already being scanned.");
    expect(restoredProjectScanNote("alreadyScanning", 2)).toBe("They're already being scanned.");
  });

  it("uses the same scan call as adding a folder, with the current performance setting", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
    const helper = app.slice(app.indexOf("const scanRestoredProject = useCallback"), app.indexOf("useEffect(() => {", app.indexOf("const scanRestoredProject = useCallback")));
    expect(helper).toContain("isScanning: rootIsScanning");
    expect(helper).toContain("await api.scanStart(ids, performanceMode)");
    expect(helper).toContain("setScanStatus(await api.scanStatus(jobId))");
  });
});
