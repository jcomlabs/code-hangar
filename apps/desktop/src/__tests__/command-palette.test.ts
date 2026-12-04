import { describe, expect, it, vi } from "vitest";

import {
  globalPaletteShortcut,
  paletteFocusIndex,
  palettePointerMayMoveFocus,
  quickOpenKeyAction,
  paletteShortcutsBlocked,
  projectScopedCommandState,
  scrollPaletteResultIntoView,
  filterPaletteCommands,
  groupPaletteCommands,
  paletteEmptyMessage,
  type PaletteCommand,
  type PaletteShortcutBlockers
} from "../commandPalette";

describe("global palette shortcuts", () => {
  it("resolves Quick Open and Commands before editable-target handling", () => {
    expect(globalPaletteShortcut("p", true)).toBe("quick-open");
    expect(globalPaletteShortcut("P", true)).toBe("quick-open");
    expect(globalPaletteShortcut("k", true)).toBe("commands");
  });

  it("does not claim shortcuts without a modifier or for unrelated keys", () => {
    expect(globalPaletteShortcut("p", false)).toBeNull();
    expect(globalPaletteShortcut("x", true)).toBeNull();
  });

  it("leaves Shift and Alt combinations to their own handlers", () => {
    for (const key of ["p", "P", "k", "K"]) {
      expect(globalPaletteShortcut(key, true, { shift: true })).toBeNull();
      expect(globalPaletteShortcut(key, true, { alt: true })).toBeNull();
      expect(globalPaletteShortcut(key, true, { shift: true, alt: true })).toBeNull();
    }
    expect(globalPaletteShortcut("k", true, { shift: false, alt: false })).toBe("commands");
  });

  it("blocks shortcuts while any modal surface owns focus", () => {
    const unblocked: PaletteShortcutBlockers = {
      quickOpen: false,
      commands: false,
      addProjects: false,
      tour: false,
      deepScan: false,
      resetAll: false,
      removeProject: false,
      rewrite: false,
      confirmation: false,
      recovery: false,
      finalRemove: false,
      shellOpen: false
    };

    expect(paletteShortcutsBlocked(unblocked)).toBe(false);
    for (const blocker of Object.keys(unblocked) as Array<keyof PaletteShortcutBlockers>) {
      expect(paletteShortcutsBlocked({ ...unblocked, [blocker]: true })).toBe(true);
    }
  });

  it("keeps the keyboard-active result inside the visible result area", () => {
    const scrollIntoView = vi.fn();
    const items = [null, { scrollIntoView }];

    expect(scrollPaletteResultIntoView(items, 1)).toBe(true);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    expect(scrollPaletteResultIntoView(items, 0)).toBe(false);
  });
});

describe("Quick open keyboard targets", () => {
  it("leaves Enter and Space to the focused result button after Tab or Shift+Tab", () => {
    expect(quickOpenKeyAction("Enter", 0, 3, 1)).toBeNull();
    expect(quickOpenKeyAction(" ", 2, 3, 1)).toBeNull();
  });

  it("preserves native Home and End text editing in the search field", () => {
    expect(quickOpenKeyAction("Home", 1, 3, -1)).toBeNull();
    expect(quickOpenKeyAction("End", 0, 3, -1)).toBeNull();
  });

  it("moves from the focused row even if the pointer highlighted another row", () => {
    expect(quickOpenKeyAction("ArrowDown", 0, 3, 1)).toEqual({ kind: "highlight", index: 2 });
    expect(quickOpenKeyAction("End", 0, 3, 1)).toEqual({ kind: "highlight", index: 2 });
  });

  it("keeps arrow selection and Enter working from the search field", () => {
    expect(quickOpenKeyAction("ArrowDown", 0, 3, -1)).toEqual({ kind: "highlight", index: 1 });
    expect(quickOpenKeyAction("Enter", 1, 3, -1)).toEqual({ kind: "open", index: 1 });
    expect(quickOpenKeyAction("Enter", 1, 0, -1)).toBeNull();
    expect(quickOpenKeyAction("Tab", 1, 3, -1)).toBeNull();
  });
});

describe("Command Palette project-scoped commands", () => {
  it("disables project commands until a project is selected", () => {
    expect(projectScopedCommandState(null)).toMatchObject({
      enabled: false,
      contextLabel: "Pick a project",
      projectHelp: "Pick a project in the sidebar first.",
      reviewHelp: "Pick a project in the sidebar first, then run its cleanup check."
    });
  });

  it("shows the selected project as the command target", () => {
    expect(projectScopedCommandState("CodeHangar")).toMatchObject({
      enabled: true,
      contextLabel: "CodeHangar",
      projectHelp: "Open CodeHangar on its Project docs tab.",
      reviewHelp: "Open the cleanup check for CodeHangar. Checking changes nothing."
    });
  });

  it("moves predictably through enabled commands with palette navigation keys", () => {
    expect(paletteFocusIndex(0, 6, "ArrowDown")).toBe(1);
    expect(paletteFocusIndex(0, 6, "ArrowUp")).toBe(5);
    expect(paletteFocusIndex(4, 6, "Home")).toBe(0);
    expect(paletteFocusIndex(1, 6, "End")).toBe(5);
    expect(paletteFocusIndex(-1, 0, "ArrowDown")).toBe(-1);
  });

  it("does not let opening or stationary pointer events steal keyboard focus", () => {
    expect(palettePointerMayMoveFocus(false, 12, 4)).toBe(false);
    expect(palettePointerMayMoveFocus(true, 0, 0)).toBe(false);
    expect(palettePointerMayMoveFocus(true, 2, 0)).toBe(true);
  });
});

describe("palette command search", () => {
  const commands: PaletteCommand[] = [
    { id: "overview", group: "Go to", label: "Overview", run: () => {} },
    { id: "deep", group: "Find", label: "Deep Scan for projects", keywords: "map discover", run: () => {} },
    { id: "folder", group: "Find", label: "Find projects in a folder or drive", keywords: "scan search", run: () => {} },
    { id: "compact", group: "Maintain", label: "Compact database", keywords: "vacuum shrink reclaim", run: () => {} }
  ];

  it("matches terms in any order across label, group and keywords", () => {
    expect(filterPaletteCommands(commands, "folder scan").map((c) => c.id)).toEqual(["folder"]);
    expect(filterPaletteCommands(commands, "vacuum").map((c) => c.id)).toEqual(["compact"]);
    // Both sit in the "Find" group; the one whose own label starts with it wins.
    expect(filterPaletteCommands(commands, "find").map((c) => c.id)).toEqual(["folder", "deep"]);
  });

  it("puts a label that starts with the query first", () => {
    expect(filterPaletteCommands(commands, "deep")[0].id).toBe("deep");
    expect(filterPaletteCommands(commands, "compact")[0].id).toBe("compact");
  });

  it("returns everything for an empty query and nothing for a miss", () => {
    expect(filterPaletteCommands(commands, "   ")).toHaveLength(commands.length);
    expect(filterPaletteCommands(commands, "sausage")).toHaveLength(0);
  });

  it("keeps groups in the order they were authored", () => {
    expect(groupPaletteCommands(commands).map((entry) => entry.group)).toEqual(["Go to", "Find", "Maintain"]);
    expect(groupPaletteCommands(commands)[1].commands.map((c) => c.id)).toEqual(["deep", "folder"]);
  });

  it("names the failed search so the user can widen it", () => {
    expect(paletteEmptyMessage("  zzz ")).toContain('"zzz"');
    expect(paletteEmptyMessage("")).toBe("No commands are available right now.");
  });
});
