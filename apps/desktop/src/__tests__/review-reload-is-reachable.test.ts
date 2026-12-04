import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

/**
 * A re-scan leaves the loaded operation plan stale. The backup then refuses,
 * correctly, with "Rebuild the preview before entering mutation mode" — and the
 * only control that rebuilds it was disabled precisely BECAUSE a preview
 * existed, reading "Review ready" like a status label rather than an action.
 *
 * So the app asked for something and then withheld the means. There was no way
 * out of that screen except leaving it and starting the whole removal flow
 * again, which is not something the message says or a user would guess.
 *
 * Reloading a review is read-only — the view's own badges say so — so nothing
 * was being protected. This pins that having a review never blocks loading
 * another, and that the control still reads as an action once one is loaded.
 */
const view = readFileSync(
  new URL("../views/ReviewImpactView.tsx", import.meta.url),
  "utf8"
) as string;

describe("a loaded review never blocks loading another", () => {
  it("does not disable the load control just because a preview exists", () => {
    const line = view
      .split("\n")
      .find((candidate) => candidate.includes("const calculateDisabled"));
    expect(line, "the calculateDisabled line is gone").toBeDefined();
    expect(line, "an existing preview must not disable its own reload").not.toContain(
      "hasExportablePreview"
    );
    // The three that SHOULD still block it: a running disk action, a load
    // already in flight, and a verified backup bound to this review — that last
    // one is what the old condition was really protecting, and a reload would
    // throw it away.
    expect(line).toContain("mutationBusy");
    expect(line).toContain("planLoading");
    expect(line).toContain("backupBound");
    expect(view).toContain("const backupBound = mutationBackupId !== null");
  });

  it("says what checking again would cost once a backup is bound to the check", () => {
    expect(view).toContain("Checking again would unlink that backup, so moving would need a new one");
  });

  it("labels the control as an action once a check is loaded", () => {
    expect(view, "\"Review ready\" reads as a status, not something to press").not.toContain(
      'hasExportablePreview ? "Review ready"'
    );
    expect(view).toContain('hasExportablePreview ? "Check again" : "Run cleanup check"');
  });

  it("says what checking again is for, since the reason is not obvious", () => {
    expect(view).toContain("after a re-scan");
    expect(view, "checking again must still be described as read-only").toContain(
      "Checking changes nothing."
    );
  });
});
