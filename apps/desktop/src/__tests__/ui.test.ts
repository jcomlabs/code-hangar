// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import {
  COUNT_UP_DURATION_MS,
  CountUp,
  compactLocalPath,
  computeCountUpValue,
  countUpEasing,
  countUpInitialValue,
  displayLocalPath,
  formatBytes,
  formatBytesAtLeast,
  formatDependentRow,
  formatTimestamp,
  groupPlanRowsForDisplay,
  helpAnchorOutOfView,
  helpTriggerHint,
  prefersReducedMotion,
  orphanReferenceStatusText,
  orphanReferenceSummary,
  placeHelpPopover,
  previewFileTypeLabel,
  quickOpenLocationLabel,
  storedBooleanPreference,
  textMentionsDependencyCache
} from "../ui";
import type { DanglingAfter } from "../types";

function dependent(overrides: Partial<DanglingAfter> = {}): DanglingAfter {
  return {
    referrerNodeId: 1,
    path: "docs/guide.md",
    missingPath: "assets/logo.png",
    confidence: "High",
    projectId: 7,
    projectName: "Website",
    dependencyKind: "reference",
    crossProject: false,
    ...overrides
  };
}

describe("UI labels", () => {
  it("uses file-name context for human preview type labels", () => {
    expect(previewFileTypeLabel({
      displayName: "package.json",
      displayPath: "package.json",
      path: "C:\\project\\package.json",
      fileKind: "markdown"
    })).toBe("Package settings (JSON)");

    expect(previewFileTypeLabel({
      displayName: "AGENTS.md",
      displayPath: "AGENTS.md",
      path: "C:\\project\\AGENTS.md",
      fileKind: "markdown"
    })).toBe("Markdown");

    expect(previewFileTypeLabel({
      displayName: "REMOTE.md",
      displayPath: "REMOTE.md",
      path: "C:\\OneDrive\\project\\REMOTE.md",
      fileKind: "cloudPlaceholder"
    })).toBe("Online-only file (not downloaded)");
  });

  it("keeps Quick Open root files distinguishable by project", () => {
    expect(quickOpenLocationLabel("README.md", "CodeHangar")).toBe("CodeHangar / README.md");
    expect(quickOpenLocationLabel("README.md")).toBe("README.md");
    expect(quickOpenLocationLabel("C:\\Users\\sample-user\\OneDrive\\Documents\\Work\\SampleAgent", null, { compactLocalPaths: true })).toBe("C:\\...\\Work\\SampleAgent");
    expect(quickOpenLocationLabel("README.md", "CodeHangar", { compactLocalPaths: true })).toBe("CodeHangar / README.md");
  });

  it("hides Windows long-path prefixes in UI labels", () => {
    expect(displayLocalPath("\\\\?\\C:\\Work\\SampleProject")).toBe("C:\\Work\\SampleProject");
    expect(displayLocalPath("\\\\?\\UNC\\server\\share\\Project")).toBe("\\\\server\\share\\Project");
    // Drive paths read with backslashes, as File Explorer shows them; other paths keep their slashes.
    expect(displayLocalPath("C:/Work/SampleProject/README.md")).toBe("C:\\Work\\SampleProject\\README.md");
    expect(displayLocalPath("/home/me/project")).toBe("/home/me/project");
    expect(quickOpenLocationLabel("\\\\?\\C:\\Work\\SampleProject", "SampleProject")).toBe("SampleProject / C:\\Work\\SampleProject");
  });

  it("compacts long local paths without losing the useful project tail", () => {
    expect(compactLocalPath("C:\\Users\\sample-user\\OneDrive\\Documents\\Work\\SampleAgent")).toBe("C:\\...\\Work\\SampleAgent");
    expect(compactLocalPath("\\\\?\\UNC\\server\\share\\workspaces\\AI\\CodeHangar")).toBe("\\\\server\\share\\...\\AI\\CodeHangar");
    expect(compactLocalPath("C:\\Work\\SampleProject")).toBe("C:\\Work\\SampleProject");
  });

  it("scales byte labels through GB and TB the way Windows Explorer does (1 KB = 1,024 bytes)", () => {
    expect(formatBytes(48241.6 * 1024 * 1024)).toBe("47.1 GB");
    expect(formatBytes(1.5 * 1024 * 1024 * 1024)).toBe("1.5 GB");
    expect(formatBytes(2 * 1024 * 1024 * 1024 * 1024)).toBe("2.0 TB");
    expect(formatBytes(2048)).toBe("2.0 KB");
    expect(formatBytes(Number.NaN)).toBe("Not known yet");
    expect(formatBytes(3 * 1024 * 1024)).not.toMatch(/KiB|MiB|GiB/);
    // "+" marks a size from a scan that stopped early, and only a known size.
    expect(formatBytesAtLeast(2048, true)).toBe("2.0 KB+");
    expect(formatBytesAtLeast(2048, false)).toBe("2.0 KB");
    expect(formatBytesAtLeast(null, true)).toBe("Not known yet");
    expect(formatBytesAtLeast(Number.NaN, true)).toBe("Not known yet");
  });

  it("uses explicit boolean preferences while preserving a default", () => {
    expect(storedBooleanPreference(null, true)).toBe(true);
    expect(storedBooleanPreference(null, false)).toBe(false);
    expect(storedBooleanPreference("true", false)).toBe(true);
    expect(storedBooleanPreference("false", true)).toBe(false);
  });
});

describe("help popover placement", () => {
  it("keeps a panel inside the right and bottom edges", () => {
    expect(placeHelpPopover(
      { left: 970, right: 1000, top: 700, bottom: 730 },
      380,
      220,
      1024,
      768
    )).toEqual({ left: 620, top: 472, maxHeight: 680, side: "above" });
  });

  it("opens below when there is room and clamps against the left edge", () => {
    expect(placeHelpPopover(
      { left: 4, right: 30, top: 20, bottom: 46 },
      360,
      180,
      800,
      600
    )).toEqual({ left: 12, top: 54, maxHeight: 534, side: "below" });
  });

  it("closes once the button scrolls out of sight, and stays open while it shows", () => {
    expect(helpAnchorOutOfView({ left: 100, right: 126, top: 200, bottom: 226 }, 1024, 768)).toBe(false);
    expect(helpAnchorOutOfView({ left: 100, right: 126, top: -40, bottom: -14 }, 1024, 768)).toBe(true);
    expect(helpAnchorOutOfView({ left: 100, right: 126, top: 790, bottom: 816 }, 1024, 768)).toBe(true);
    // A button that left the page reports an empty box.
    expect(helpAnchorOutOfView({ left: 0, right: 0, top: 0, bottom: 0 }, 1024, 768)).toBe(true);
  });

  it("closes once the button slides under a sticky header, not only past the window's top", () => {
    // .tool-workspace-header sticks over the scroll area down to y=180.
    const band = { top: 180, bottom: 700 };
    expect(helpAnchorOutOfView({ left: 100, right: 126, top: 150, bottom: 176 }, 1024, 768, band)).toBe(true);
    expect(helpAnchorOutOfView({ left: 100, right: 126, top: 175, bottom: 201 }, 1024, 768, band)).toBe(false);
    expect(helpAnchorOutOfView({ left: 100, right: 126, top: 690, bottom: 716 }, 1024, 768, band)).toBe(true);
    const source = readFileSync(new URL("../ui.tsx", import.meta.url), "utf8") as string;
    expect(source).toContain("helpAnchorOutOfView(anchor, window.innerWidth, window.innerHeight, helpTriggerVisibleBand(trigger, window.innerHeight))");
  });

  it("never doubles the punctuation of a title that is a question", () => {
    expect(helpTriggerHint("What is this?", "Which option should I pick?")).toBe("What is this? Opens a simple explanation of Which option should I pick?");
    expect(helpTriggerHint("What is this?", "Recovery")).toBe("What is this? Opens a simple explanation of Recovery.");
  });

  it("labels the button What is this? and gives the panel a close button", () => {
    const source = readFileSync(new URL("../ui.tsx", import.meta.url), "utf8") as string;
    expect(source).toContain('label = "What is this?"');
    expect(source).toContain("aria-label={compact ? `${label} ${title}` : undefined}");
    expect(source).toContain('className="help-popover-close"');
    expect(source).toContain('aria-label="Close"');
  });
});

describe("empty dates", () => {
  it("say Not known yet instead of a bare dash", () => {
    expect(formatTimestamp(null)).toBe("Not known yet");
    expect(formatTimestamp(Number.NaN)).toBe("Not known yet");
  });
});

describe("count-up animation math", () => {
  it("uses an explicit lower mount origin without turning decreases into animations", () => {
    expect(countUpInitialValue(240, 0)).toBe(0);
    expect(countUpInitialValue(10, 20)).toBe(10);
    expect(countUpInitialValue(10)).toBe(10);
  });

  it("eases out: fast at the start, settling at the end", () => {
    expect(countUpEasing(0)).toBe(0);
    expect(countUpEasing(1)).toBe(1);
    // Ease-out is past the halfway value at the midpoint of time.
    expect(countUpEasing(0.5)).toBeGreaterThan(0.5);
    // Monotonic and clamped outside [0,1].
    expect(countUpEasing(-1)).toBe(0);
    expect(countUpEasing(2)).toBe(1);
  });

  it("holds the start value at t=0 and lands exactly on the target at the end", () => {
    expect(computeCountUpValue(0, 240, 0)).toBe(0);
    expect(computeCountUpValue(0, 240, COUNT_UP_DURATION_MS)).toBe(240);
    // Overshooting time never exceeds the target.
    expect(computeCountUpValue(0, 240, COUNT_UP_DURATION_MS * 2)).toBe(240);
  });

  it("returns an in-between integer partway through the sweep", () => {
    const mid = computeCountUpValue(0, 1000, COUNT_UP_DURATION_MS / 2);
    expect(mid).toBeGreaterThan(0);
    expect(mid).toBeLessThan(1000);
    expect(Number.isInteger(mid)).toBe(true);
  });

  it("snaps immediately for a zero-length or non-positive duration", () => {
    expect(computeCountUpValue(0, 240, 10, 0)).toBe(240);
  });
});

describe("count-up inside a live region (UI-6)", () => {
  it("keeps the plain markup when it is not announced", () => {
    expect(renderToStaticMarkup(createElement(CountUp, { value: 12 }))).toBe("<span>12</span>");
  });

  it("hides the moving digits and reads only the final value once", () => {
    const html = renderToStaticMarkup(
      createElement(CountUp, { value: 2048, startFrom: 0, format: formatBytes, announceFinal: true })
    );
    expect(html).toBe(
      `<span><span aria-hidden="true">${formatBytes(0)}</span><span class="visually-hidden">${formatBytes(2048)}</span></span>`
    );
  });
});

// isPriorityContextStatus (ui.tsx) spots a project doc by the words "priority context" in the
// backend reason, because OrphanStatus has no project-doc field. Read the reason from the producer
// itself, hangar-db load_node_orphan_status, so dropping the marker there fails here.
const hangarDb = readFileSync(new URL("../../../../crates/hangar-db/src/lib.rs", import.meta.url), "utf8") as string;
const fixtureSource = readFileSync(new URL("../fixtures.ts", import.meta.url), "utf8") as string;
const PROJECT_DOC_BACKEND_REASON = hangarDb.match(/if is_context \{\s*return Ok\(OrphanStatus \{[\s\S]*?reason: Some\("([^"]+)"/)?.[1] ?? "";

describe("orphan reference labels", () => {
  it("keeps the project-doc marker in the backend reason and in the example projects", () => {
    expect(PROJECT_DOC_BACKEND_REASON, "hangar-db no longer gives project docs their own reason").not.toBe("");
    expect(PROJECT_DOC_BACKEND_REASON).toMatch(/priority context/i);
    expect(PROJECT_DOC_BACKEND_REASON).toBe("Project docs (priority context files) are never listed under Files with no known links.");
    // The example projects use the same words, so the fixture build recognises project docs too.
    expect(fixtureSource).toContain(`"${PROJECT_DOC_BACKEND_REASON}"`);
  });

  it("does not call priority context a known reference when no refs are counted", () => {
    const status = {
      nodeId: 1,
      projectId: 10,
      evaluated: true,
      isCandidate: false,
      candidateKind: null,
      confidence: null,
      // The real hangar-db reason, read from its source; "priority context" is only the marker.
      reason: PROJECT_DOC_BACKEND_REASON,
      incomingReferences: 0,
      protectedOrSensitive: false,
      physicalBytes: 1024,
      footprintPartial: false
    };

    expect(orphanReferenceSummary(true, status)).toMatchObject({
      state: "Project doc (never flagged)",
      countLabel: "0",
      reason: "Project docs are never listed under Files with no known links."
    });
    expect(orphanReferenceSummary(true, status).state).not.toBe("Links found");
    expect(orphanReferenceSummary(true, status).reason).not.toMatch(/priority context/i);
    expect(orphanReferenceStatusText("README.md", status)).toBe(
      "README.md is a project doc, so it's never listed under Files with no known links, even when nothing links to it."
    );
  });

  it("keeps true orphan candidates explicit and non-destructive", () => {
    const status = {
      nodeId: 2,
      projectId: 10,
      evaluated: true,
      isCandidate: true,
      candidateKind: "image",
      confidence: "High",
      reason: "Image with no known links",
      incomingReferences: 0,
      protectedOrSensitive: false,
      physicalBytes: 4096,
      footprintPartial: false
    };

    expect(orphanReferenceSummary(true, status)).toMatchObject({
      state: "No known links",
      tone: "review",
      countLabel: "0",
      // A hint is never "Sure", even when the backend rates it High.
      confidenceLabel: "How sure: Very likely"
    });
    expect(orphanReferenceStatusText("unused.png", status)).toContain("That's a hint, not a reason to delete it.");
    expect(orphanReferenceStatusText("unused.png", status)).not.toMatch(/safe to delete|can be deleted/i);
  });

  it("never says a kind of file that isn't checked had no links found", () => {
    // hangar-db load_node_orphan_status: evaluated, not listed, no links counted,
    // because only media, model and data files are checked.
    const status = {
      nodeId: 3,
      projectId: 10,
      evaluated: true,
      isCandidate: false,
      candidateKind: null,
      confidence: null,
      reason: "Only media, model and data files are checked for links, so this kind of file isn't listed.",
      incomingReferences: 0,
      protectedOrSensitive: false,
      physicalBytes: 2048,
      footprintPartial: false
    };

    const summary = orphanReferenceSummary(true, status);
    expect(summary.state).toBe("Not flagged");
    expect(summary.state).not.toBe("No links found");
    expect(summary.state).not.toBe("No known links");
    expect(summary.reason).toBe(status.reason);
    expect(orphanReferenceStatusText("index.ts", status)).toBe("index.ts isn't the kind of file listed under Files with no known links.");
  });

  it("shows no count and no verdict while the link check can't run yet", () => {
    const status = {
      nodeId: 4,
      projectId: 10,
      evaluated: false,
      isCandidate: false,
      candidateKind: null,
      confidence: null,
      reason: "The link check is still running, so Code Hangar can't tell yet whether anything links here.",
      incomingReferences: 3,
      protectedOrSensitive: false,
      physicalBytes: 2048,
      footprintPartial: false
    };

    expect(orphanReferenceSummary(true, status)).toMatchObject({
      state: "Can't check yet",
      tone: "idle",
      countLabel: "not known yet",
      confidenceLabel: "How sure: Can't tell",
      reason: status.reason
    });
    expect(orphanReferenceSummary(true, status).countLabel).not.toMatch(/^\d+$/);
    expect(orphanReferenceSummary(true, status).state).not.toMatch(/Not flagged|No known links|Links found/);
    expect(orphanReferenceStatusText("logo.png", status)).toBe(`logo.png: ${status.reason}`);
  });
});

describe("dependent row segmentation", () => {
  it("keeps the referrer→target path as the strong primary", () => {
    const row = formatDependentRow(dependent());
    expect(row.primary).toBe("docs/guide.md → assets/logo.png");
  });

  it("emits no secondary facts for a same-project reference dependent", () => {
    // Parity with the old string, which was just the bare "path → missingPath".
    expect(formatDependentRow(dependent()).segments).toEqual([]);
  });

  it("flags a cross-project dependent with a ⚠ warn pill and its owning project", () => {
    const row = formatDependentRow(dependent({ crossProject: true, projectName: "Docs Site" }));
    expect(row.segments).toEqual([
      { text: "⚠ in another project", tone: "warn" },
      { text: "Docs Site" }
    ]);
  });

  it("does not add an 'in project' fact for a cross-project dependent with no project name", () => {
    const row = formatDependentRow(dependent({ crossProject: true, projectName: null }));
    expect(row.segments).toEqual([{ text: "⚠ in another project", tone: "warn" }]);
  });

  it("tags a workflow dependency as a muted tag, preserving all facts together", () => {
    const row = formatDependentRow(dependent({ crossProject: true, projectName: "Pipelines", dependencyKind: "workflow" }));
    expect(row.primary).toBe("docs/guide.md → assets/logo.png");
    expect(row.segments).toEqual([
      { text: "⚠ in another project", tone: "warn" },
      { text: "Pipelines" },
      { text: "workflow", tone: "tag" }
    ]);
  });

  it("splits dependency-cache rows out of the direct list without dropping them", () => {
    const cacheA = { primary: ".local/cargo/registry/src/index.crates.io-abc/aho-corasick/.github/workflows/ci.yml → .local/cargo/registry/src/index.crates.io-abc/aho-corasick/README.md" };
    const direct = { primary: "src/main.rs → README.md" };
    const cacheB = { primary: "node_modules/pkg/index.js → node_modules/pkg/README.md" };
    const grouped = groupPlanRowsForDisplay([cacheA, direct, cacheB]);

    // Direct list keeps only non-cache rows; the cache rows are preserved verbatim
    // (grouped, never dropped) so a sensitive file inside a cache stays reachable.
    expect(grouped.rows).toEqual([direct]);
    expect(grouped.cacheRows).toEqual([cacheA, cacheB]);
  });

  it("treats Python virtualenv package folders as dependency caches", () => {
    expect(textMentionsDependencyCache("C:\\AI\\App\\.venv\\Lib\\site-packages\\llvmlite\\binding\\llvmlite.dll")).toBe(true);
    expect(textMentionsDependencyCache("venv/lib/python3.12/site-packages/pkg/module.py")).toBe(true);
  });

  it("leaves the list untouched and reports no cache rows when nothing lives in a cache", () => {
    const rows = [{ primary: "src/main.rs → README.md" }, { primary: "docs/guide.md → LICENSE" }];
    const grouped = groupPlanRowsForDisplay(rows);
    expect(grouped.rows).toEqual(rows);
    expect(grouped.cacheRows).toEqual([]);
  });

  it("routes every row to the cache group when all rows are inside caches (direct list empty)", () => {
    const rows = [
      { primary: "node_modules/a/index.js → node_modules/a/README.md" },
      { primary: "vendor/b/lib.go → vendor/b/README.md" }
    ];
    const grouped = groupPlanRowsForDisplay(rows);
    expect(grouped.rows).toEqual([]);
    expect(grouped.cacheRows).toEqual(rows);
    // No information loss: direct + cache always reconstitutes the full input set.
    expect([...grouped.rows, ...grouped.cacheRows]).toEqual(rows);
  });
});

describe("reduced-motion resolution", () => {
  it("honours an explicit override in either direction", () => {
    expect(prefersReducedMotion(true)).toBe(true);
    expect(prefersReducedMotion(false)).toBe(false);
  });

  it("defaults to no reduction when matchMedia is unavailable (node/SSR)", () => {
    // The node test environment has no window.matchMedia; the guard must not throw.
    expect(prefersReducedMotion()).toBe(false);
  });
});
