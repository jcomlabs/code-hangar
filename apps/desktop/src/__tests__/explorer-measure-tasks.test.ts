import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { explorerMeasureTaskLabel } from "../ExplorerMeasureTasks";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");

// The measurement that starts after Find all runs with the Explorer closed, so Running
// tasks must list it, with the Explorer's own Stop, and never say "Nothing running".
describe("Explorer measurements in Running tasks", () => {
  it("names the folder being measured", () => {
    expect(explorerMeasureTaskLabel({ path: "C:\\" })).toBe("Measuring the size of C:\\");
  });

  it("lives in App, so the automatic measurement after Find all is listed too", () => {
    const app = read("../App.tsx");
    expect(app).toContain("<ExplorerMeasureTasks signal={explorerMeasureSignal} />");
  });

  it("is woken when the Explorer starts a measurement, and polls only while one runs", () => {
    const explorer = read("../views/ExplorerView.tsx");
    expect(explorer.match(/announceExplorerMeasureStarted\(\);/g)?.length).toBe(2);
    const tasks = read("../ExplorerMeasureTasks.tsx");
    expect(tasks).toContain("if (!anyRunning) return;");
    expect(tasks).toContain("api.explorerMeasureStop(job.drive)");
  });
});
