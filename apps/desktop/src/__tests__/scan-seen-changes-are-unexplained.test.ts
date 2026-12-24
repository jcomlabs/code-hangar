import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

/**
 * "What changed" combined three sources that each carry provenance: an edit made
 * in Code Hangar, a Git record, an AI conversation. Files that simply appeared
 * in the folder carry none, so they were left out — and on a project with no Git
 * and no linked conversation, which is most AI project folders, seven new files
 * could land and the page would report "2 recorded changes across 1 file" and
 * look complete.
 *
 * `docs/ui_principles.md` settles how to fix that rather than leaving it to
 * taste: background freshness must never "claim that a correlated app caused an
 * observed file change", and "Do not overstate inferred relationships." So the
 * files are shown and counted, and named as unexplained — understating what
 * happened misleads as surely as overstating who did it.
 *
 * This pins both halves: the block exists, and it never reaches for the `apps`
 * correlation the event carries.
 */
const view = readFileSync(new URL("../views/RecapView.tsx", import.meta.url), "utf8") as string;
const block = view.slice(view.indexOf("function ScanSeenChanges"), view.indexOf("export function RecapChangeSet"));

describe("files the scan saw, shown without a culprit", () => {
  it("is rendered by the recap, after the explained changes", () => {
    expect(block, "the unexplained-changes block is gone").toBeTruthy();
    expect(view).toContain("<ScanSeenChanges projectId={projectId} shownWith={changeSet} />");
    const render = view.indexOf("<ScanSeenChanges projectId={projectId} shownWith={changeSet} />");
    expect(render).toBeGreaterThan(view.indexOf("<RecapChangeSet changeSet={changeSet} savedReview="));
  });

  it("never attributes a change to a correlated app", () => {
    // FileChangeEvent carries `apps`. The principles forbid presenting it as the
    // cause, so this block must not read it at all.
    expect(block, "the principles forbid naming an app as the cause").not.toContain(".apps");
    expect(block).toContain("will not guess which app was responsible");
  });

  it("says plainly that nothing above explains them", () => {
    expect(block).toContain("no recorded cause");
    expect(block).toContain("no Git record");
  });

  it("stays quiet when there is nothing to add", () => {
    // It is additional context, never the reason the page exists: an empty or
    // failed timeline must render nothing rather than an error.
    expect(block).toContain("if (!events || events.length === 0) return null;");
    expect(block, "a missing timeline must not surface as a failure").toContain("if (live) setEvents([]);");
  });

  it("reuses a themed container instead of inventing one", () => {
    // A new class here would be missed by the OLED block further down styles.css,
    // the way earlier additions to this app were.
    expect(block).toContain('className="recap-coverage"');
  });
});
