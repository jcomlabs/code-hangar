import { createElement } from "react";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import {
  SCAN_ROOT_PREVIEW_LIMIT,
  SettingsAppearanceView,
  SettingsDiagnosticsExportCard,
  SettingsProtectionView,
  automationCliProfileError,
  automationPermissionLabel,
  filterScanRoots,
  previewScanRoots,
  protectionVisibilityFlags,
  protectionVisibilityMode,
  scanRootListSummaryLabel,
  summarizeScanRoots
} from "../views/SettingsView";
import type { ScanRoot } from "../types";

const roots: ScanRoot[] = [
  { id: 1, path: "C:\\Work\\CodeHangar", enabled: true },
  { id: 2, path: "C:\\Work\\Archive\\OldProject", enabled: false },
  { id: 3, path: "D:\\Models\\SharedCache", enabled: true }
];

const SETTINGS_LOCAL_INTERNET_SENTENCE =
  "Code Hangar itself does not connect to the internet. A project check or installed tool you explicitly start can run its own code and may connect under your computer's network rules.";

/** The Settings copy that says what this edition does with the internet (see voice-and-terms). */
function settingsSystemViewSource(): string {
  return readFileSync(new URL("../views/SettingsSystemView.tsx", import.meta.url), "utf8") as string;
}

describe("the Settings internet line", () => {
  it("says what the Local edition does, and what the person's own started code may do", () => {
    const source = settingsSystemViewSource();
    // The words the interface wording contract requires in this edition. "This version never uses it."
    // promised the whole PC was offline, which no edition can promise once a started project
    // check or tool runs its own code (adversarial review, 4 Oct 2026).
    expect(source).toContain(SETTINGS_LOCAL_INTERNET_SENTENCE);
    expect(source).not.toContain("This version never uses it.");
  });

  it("says the Connector edition goes online only after the first-use question, and only when the person sends", () => {
    expect(settingsSystemViewSource()).toContain("Only after you allow it: the first time Code Hangar would go online, Windows asks you.");
    expect(settingsSystemViewSource()).toContain("only when you send something to an online AI service you set up");
  });
});

describe("plain-language tool permissions", () => {
  it.each([
    ["read_structure", "See project files and folders"],
    ["read_graph", "See file links and cleanup findings"],
    ["read_body", "Read file contents"],
    ["comments_read", "Read comments"],
    ["comments_write", "Write its own comments"],
    ["build_plan", "Run a cleanup check"],
    ["execute_plan", "Make changes and ask to delete"],
    ["history_search", "Search project conversations"]
  ])("explains %s without exposing its internal name as the label", (id, label) => {
    expect(automationPermissionLabel(id)).toBe(label);
  });

  it("keeps unknown permission identifiers visible rather than mislabelling their authority", () => {
    expect(automationPermissionLabel("future_permission")).toBe("Other permission (future_permission)");
  });
});

describe("CLI profile names", () => {
  it.each(["default", "codex", "team-2", "a1"])("accepts %s", (profile) => {
    expect(automationCliProfileError(profile)).toBeNull();
  });

  it.each(["", "Default", "2team", "team--2", "team-", "team_name", "a".repeat(33)])("refuses %s", (profile) => {
    expect(automationCliProfileError(profile)).toBeTruthy();
  });
});

describe("Settings scan-root filtering", () => {
  it("summarizes scan roots for the Settings health strip", () => {
    expect(summarizeScanRoots(roots)).toEqual({
      total: 3,
      enabled: 2,
      disabled: 1
    });
  });

  it("filters registered roots by path text", () => {
    expect(filterScanRoots(roots, "archive", "all").map((root) => root.id)).toEqual([2]);
    expect(filterScanRoots(roots, "Work", "all").map((root) => root.id)).toEqual([1, 2]);
  });

  it("combines path search with enabled-state filters", () => {
    expect(filterScanRoots(roots, "Work", "enabled").map((root) => root.id)).toEqual([1]);
    expect(filterScanRoots(roots, "Work", "disabled").map((root) => root.id)).toEqual([2]);
  });

  it("compacts long root lists until the user expands or searches", () => {
    const longRoots = Array.from({ length: SCAN_ROOT_PREVIEW_LIMIT + 4 }, (_, index) => ({
      id: index + 1,
      path: `C:\\Root\\${index + 1}`,
      enabled: true
    }));

    const compact = previewScanRoots(longRoots);
    const expanded = previewScanRoots(longRoots, { expanded: true });
    const searched = previewScanRoots(longRoots, { searchActive: true });

    expect(compact.compacted).toBe(true);
    expect(compact.roots).toHaveLength(SCAN_ROOT_PREVIEW_LIMIT);
    expect(compact.hiddenCount).toBe(4);
    expect(scanRootListSummaryLabel(compact, longRoots.length)).toBe(`Showing ${SCAN_ROOT_PREVIEW_LIMIT} of ${longRoots.length}`);
    expect(expanded.roots).toHaveLength(longRoots.length);
    expect(scanRootListSummaryLabel(expanded, longRoots.length)).toBe(`${longRoots.length} folders`);
    expect(searched.roots).toHaveLength(longRoots.length);
  });
});

describe("Settings appearance choices", () => {
  it("exposes the selected text size and density as pressed controls", () => {
    const html = renderToStaticMarkup(createElement(SettingsAppearanceView, {
      fontSize: "comfortable",
      setFontSize: () => undefined,
      density: "comfortable",
      setDensity: () => undefined,
      contrast: "standard",
      setContrast: () => undefined,
      reduceMotion: false,
      setReduceMotion: () => undefined,
      themeMode: "light",
      setThemeMode: () => undefined,
      showTopbarNav: true,
      setShowTopbarNav: () => undefined,
      showAllProjectPaths: true,
      setShowAllProjectPaths: () => undefined,
      searchIncludeCode: false,
      setSearchIncludeCode: () => undefined,
      demosVisible: false,
      demoVisibilityAutomatic: true,
      setDemosVisible: () => undefined,
      startupPreferences: {
        destination: "overview",
        leftPane: "open",
        rightPane: "remember",
        documentSidebar: "hide",
        documentDetails: "keep"
      },
      setStartupPreferences: () => undefined,
      replayTour: () => undefined,
      resetLayout: () => undefined
    }));

    expect(html.match(/aria-pressed="true"/g)).toHaveLength(3);
    expect(html).toContain('role="group" aria-label="Text size"');
    expect(html).toContain('role="group" aria-label="Spacing"');
    expect(html).toContain("Navigation and project list");
    // Search inside files reads code only when the person turns it on (off by default).
    expect(html).toContain("Include code files");
    expect(html).toMatch(/<input type="checkbox"\/><span><strong>Include code files<\/strong>/);
    expect(html).toContain("On startup");
    expect(html).toContain("Startup and navigation");
    expect(html).toContain("Examples, tour and panel sizes");
    expect(html).not.toMatch(/\bdemos?\b/i);
    expect(html).toContain('aria-label="Startup workspace"');
    expect(html).toContain('aria-label="Project sidebar on startup"');
    expect(html).toContain('aria-label="Details panel on startup"');
    expect(html).toContain('<option value="overview" selected="">Overview</option>');
    expect(html).toContain('<option value="open" selected="">Open</option>');
    expect(html).toContain('<option value="remember" selected="">As I left it</option>');
    // When you open a document: two rows like the startup ones, defaults selected.
    expect(html).toContain("When you open a document");
    expect(html.indexOf("When you open a document")).toBeGreaterThan(html.indexOf('aria-label="Details panel on startup"'));
    expect(html).toContain('aria-label="Project sidebar when you open a document"');
    expect(html).toContain('aria-label="Details panel when you open a document"');
    expect(html).toContain('<option value="hide" selected="">Hide it to make room</option>');
    expect(html).toContain('<option value="keep">Leave it as it is</option>');
    expect(html).toContain('<option value="keep" selected="">Leave it as it is</option>');
    expect(html).toContain('<option value="close">Close it</option>');
    expect(html).toContain("Replay welcome tour");
    // Light or dark is chosen right here, with the same theme the top-bar switch changes.
    expect(html).toContain('role="group" aria-label="Light or dark"');
    expect(html).toMatch(/aria-pressed="true"[^>]*>Light<\/button>/);
    expect(html).not.toContain("use the Light/Dark switch in the top bar.");
  });
});

describe("Settings diagnostics export", () => {
  it("states the privacy boundary before creating a support bundle", () => {
    const html = renderToStaticMarkup(createElement(SettingsDiagnosticsExportCard));

    expect(html).toContain("Support file");
    expect(html).toContain("Save a support file…");
    // Privacy promise: no project identity and no file or conversation content, ever.
    expect(html).toContain("Code Hangar never puts project names, paths, file contents or conversations in it.");
    expect(html).toContain("It leaves out project names, file names, paths, conversations, prompts, code, diffs, logs, addresses, keys and model settings.");
    expect(html).not.toContain("by construction");
  });
});

describe("Settings protection visibility", () => {
  it("maps the two policy flags to one clear visibility mode", () => {
    expect(protectionVisibilityMode(false, false)).toBe("locked");
    expect(protectionVisibilityMode(true, false)).toBe("reveal");
    expect(protectionVisibilityMode(true, true)).toBe("auto");
    expect(protectionVisibilityMode(false, true)).toBe("locked");

    expect(protectionVisibilityFlags("locked")).toEqual({
      allowSensitiveReveal: false,
      relaxNonStrongPreview: false
    });
    expect(protectionVisibilityFlags("reveal")).toEqual({
      allowSensitiveReveal: true,
      relaxNonStrongPreview: false
    });
    expect(protectionVisibilityFlags("auto")).toEqual({
      allowSensitiveReveal: true,
      relaxNonStrongPreview: true
    });
  });

  it("renders the three session modes as real pressed controls", () => {
    const html = renderToStaticMarkup(createElement(SettingsProtectionView, {
      zones: [],
      zoneAllowSensitiveReveal: true,
      zoneRelaxNonStrongPreview: false,
      onVisibilityChange: () => undefined,
      zoneShowProtectedMetadata: false,
      setZoneShowProtectedMetadata: () => undefined
    }));

    expect(html).toContain('role="group" aria-label="Show private file contents"');
    expect(html.match(/aria-pressed="true"/g)).toHaveLength(1);
    expect(html.match(/aria-pressed="false"/g)).toHaveLength(2);
    // Per-file showing needs a confirmation each time, nothing shown is kept, and .ssh never opens.
    expect(html).toContain("You can show one private file at a time, after you confirm.");
    expect(html).toContain("Nothing you show is saved or searched.");
    expect(html).toContain("Files inside a .ssh folder stay hidden.");
    expect(html).toContain("Your choice resets when you close Code Hangar.");
    // The status pill repeats the chosen option's own name.
    expect(html.match(/Let me show individual files/g)).toHaveLength(2);
    expect(html).not.toContain("Auto-preview while I browse");
    expect(html).not.toContain("Non-strong");
  });
});
