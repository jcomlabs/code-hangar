import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import type { MutationActivityLog } from "../types";
import { recoveryPageView } from "../views/RecoveryActivityPages";

// 24 Nov review: Recovery's pages of backups and past actions had no tests of their own.
const log = (next: number | null, tag: string): MutationActivityLog => ({
  enabled: true,
  operations: [],
  items: [],
  backups: [],
  storedEntries: [],
  backupsNextBeforeId: next,
  operationsNextBeforeId: next === null ? null : next + 1000,
  message: tag
} as unknown as MutationActivityLog);

describe("Recovery pages", () => {
  const recent = log(80, "recent");
  const base = { section: "backups" as const, recent, enabled: true, expanded: true, cursors: [] as number[], loaded: null, failure: null };

  it("shows the recent list on page 1, with the next cursor of its own section", () => {
    const view = recoveryPageView(base);
    expect(view.log).toBe(recent);
    expect(view.page).toBe(1);
    expect(view.next).toBe(80);
    expect(recoveryPageView({ ...base, section: "operations" }).next).toBe(1080);
    expect(view.loading).toBe(false);
  });

  it("keeps the shown page while the next one loads, then shows it", () => {
    const cursors = [80];
    const loading = recoveryPageView({ ...base, cursors });
    expect(loading.loading).toBe(true);
    expect(loading.log).toBe(recent);
    const older = log(40, "older");
    const shown = recoveryPageView({ ...base, cursors, loaded: { cursors, recent, log: older } });
    expect(shown.loading).toBe(false);
    expect(shown.log).toBe(older);
    expect(shown.page).toBe(2);
    expect(shown.next).toBe(40);
  });

  it("ignores an answer or a failure for another request", () => {
    const cursors = [80, 40];
    const stale = recoveryPageView({ ...base, cursors, loaded: { cursors: [80], recent, log: log(40, "older") }, failure: { cursors: [80], recent, cause: "old" } });
    expect(stale.error).toBeNull();
    expect(stale.loading).toBe(true);
    // A new Recovery snapshot makes an older answer stale too.
    const fresh = log(80, "fresh");
    expect(recoveryPageView({ ...base, recent: fresh, cursors: [80], loaded: { cursors: [80], recent, log: log(40, "older") } }).loading).toBe(true);
  });

  it("shows the failure of the exact request, without loading forever", () => {
    const cursors = [80];
    const failed = recoveryPageView({ ...base, cursors, failure: { cursors, recent, cause: "disk busy" } });
    expect(failed.error?.cause).toBe("disk busy");
    expect(failed.loading).toBe(false);
  });

  it("collapsed or without file actions, only the recent list counts", () => {
    expect(recoveryPageView({ ...base, expanded: false, cursors: [80] }).log).toBe(recent);
    expect(recoveryPageView({ ...base, enabled: false, cursors: [80] }).loading).toBe(false);
  });

  it("the hook uses this view, not its own copy", () => {
    const source = readFileSync(new URL("../views/RecoveryActivityPages.tsx", import.meta.url), "utf8");
    expect(source).toContain("= recoveryPageView({ section, recent, enabled, expanded, cursors, loaded, failure });");
  });
});
