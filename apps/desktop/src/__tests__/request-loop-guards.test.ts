import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
// Settings › System is lazy-loaded from its own module; App passes the loader down to it.
const systemView = readFileSync(new URL("../views/SettingsSystemView.tsx", import.meta.url), "utf8") as string;

/**
 * A class of bug this file exists to keep out.
 *
 * An effect that loads something on demand usually guards with "do I already
 * have it?". That guard is correct while the load succeeds and wrong the moment
 * it fails: a failed load leaves the value missing, which the guard reads as
 * "not fetched yet", so the effect fires again the instant the previous attempt
 * finishes failing. The result is an unbounded request loop that runs for as
 * long as the pane is open, with nothing on screen to suggest it.
 *
 * The fix is always the same shape: "still missing" is not "ask again". Attempt
 * automatically once, latch that attempt somewhere a re-render cannot reset,
 * and leave retrying to an explicit control.
 */
describe("on-demand loads cannot retry themselves forever", () => {
  it("attempts the system resource profile once per visit, not once per render", () => {
    expect(app).toContain("const resourceProfileAutoAttempted = useRef(false);");
    expect(app).toContain("resourceProfileAutoAttempted.current = true;");
    // The latch must be part of the early-return guard, or it is decorative.
    expect(app).toContain(
      "if (resourceProfile || resourceProfileLoading || resourceProfileAutoAttempted.current)"
    );
  });

  it("re-arms that attempt when the pane is left, so returning still tries", () => {
    // A latch that never resets would mean a transient failure is permanent for
    // the rest of the session, which trades one bug for a quieter one.
    expect(app).toContain("resourceProfileAutoAttempted.current = false;");
  });

  it("keeps an explicit way to retry, so the latch never strands the user", () => {
    expect(systemView).toContain("onClick={() => void loadSystemResourceProfile()}");
    expect(app).toContain("loadSystemResourceProfile={loadSystemResourceProfile}");
  });

  it("holds the latch in a ref, which a re-render cannot reset", () => {
    // useState here would be reset by the very re-render the failure causes.
    expect(app).not.toMatch(/const \[resourceProfileAutoAttempted/);
  });
});
