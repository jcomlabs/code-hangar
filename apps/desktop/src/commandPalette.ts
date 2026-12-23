export interface ProjectScopedCommandState {
  enabled: boolean;
  contextLabel: string;
  projectHelp: string;
  reviewHelp: string;
}

export interface PaletteShortcutBlockers {
  quickOpen: boolean;
  commands: boolean;
  addProjects: boolean;
  tour: boolean;
  deepScan: boolean;
  resetAll: boolean;
  removeProject: boolean;
  rewrite: boolean;
  confirmation: boolean;
  recovery: boolean;
  /** Recovery › Delete permanently review, which keeps its own focus code. */
  finalRemove: boolean;
  /** The "how to open this folder" choice after an open from Windows. */
  shellOpen: boolean;
}

export interface PaletteScrollable {
  scrollIntoView(options?: ScrollIntoViewOptions): void;
}

export type PaletteNavigationKey = "ArrowDown" | "ArrowUp" | "Home" | "End";
export type GlobalPaletteShortcut = "quick-open" | "commands" | null;

export function globalPaletteShortcut(
  key: string,
  ctrlOrMeta: boolean,
  modifiers: { shift?: boolean; alt?: boolean } = {}
): GlobalPaletteShortcut {
  if (!ctrlOrMeta) return null;
  if (modifiers.shift || modifiers.alt) return null;
  if (key.toLowerCase() === "p") return "quick-open";
  if (key.toLowerCase() === "k") return "commands";
  return null;
}

export function paletteShortcutsBlocked(blockers: PaletteShortcutBlockers): boolean {
  return Object.values(blockers).some(Boolean);
}

export function scrollPaletteResultIntoView(
  items: ArrayLike<PaletteScrollable | null>,
  activeIndex: number
): boolean {
  const activeItem = items[activeIndex];
  if (!activeItem) return false;
  activeItem.scrollIntoView({ block: "nearest" });
  return true;
}

export function paletteFocusIndex(
  currentIndex: number,
  itemCount: number,
  key: PaletteNavigationKey
): number {
  if (itemCount <= 0) return -1;
  if (key === "Home") return 0;
  if (key === "End") return itemCount - 1;
  if (key === "ArrowDown") return currentIndex < 0 ? 0 : (currentIndex + 1) % itemCount;
  return currentIndex < 0 ? itemCount - 1 : (currentIndex <= 0 ? itemCount - 1 : currentIndex - 1);
}

/** In the field, arrows highlight a result while typing keeps its caret. Tabbing
 * into the results gives their native buttons ownership of Enter and Space. */
export function quickOpenKeyAction(
  key: string, activeIndex: number, resultCount: number, focusedResult: number
): { kind: "highlight" | "open"; index: number } | null {
  if (resultCount === 0) return null;
  const inSearchField = focusedResult < 0;
  if (key === "ArrowDown" || key === "ArrowUp" || (!inSearchField && (key === "Home" || key === "End"))) {
    return { kind: "highlight", index: paletteFocusIndex(inSearchField ? activeIndex : focusedResult, resultCount, key) };
  }
  if (key === "Enter" && inSearchField && activeIndex >= 0 && activeIndex < resultCount) {
    return { kind: "open", index: activeIndex };
  }
  return null;
}

export function palettePointerMayMoveFocus(
  pointerFocusReady: boolean,
  movementX: number,
  movementY: number
): boolean {
  return pointerFocusReady && (movementX !== 0 || movementY !== 0);
}

export function projectScopedCommandState(projectName?: string | null): ProjectScopedCommandState {
  const selectedName = projectName?.trim();
  if (!selectedName) {
    return {
      enabled: false,
      contextLabel: "Pick a project",
      projectHelp: "Pick a project in the sidebar first.",
      reviewHelp: "Pick a project in the sidebar first, then run its cleanup check."
    };
  }

  return {
    enabled: true,
    contextLabel: selectedName,
    projectHelp: `Open ${selectedName} on its Project docs tab.`,
    reviewHelp: `Open the cleanup check for ${selectedName}. Checking changes nothing.`
  };
}

export interface PaletteCommand {
  id: string;
  /** Section heading the command is listed under. */
  group: string;
  label: string;
  /** Extra words that should match this command, e.g. "vacuum shrink". */
  keywords?: string;
  /** Hover explanation, shown in the status bar like every other control. */
  hint?: string;
  shortcut?: string;
  /** Short pill after the label, e.g. the project a command applies to. */
  contextLabel?: string;
  disabled?: boolean;
  run: () => void;
}

function commandHaystack(command: PaletteCommand): string {
  return `${command.label} ${command.group} ${command.keywords ?? ""}`.toLowerCase();
}

/**
 * Every whitespace-separated term must appear somewhere in the command's label,
 * group or keywords, so "scan folder" finds "Find projects in a folder or drive"
 * regardless of word order. Commands whose label starts with the query come
 * first; the original order is preserved within each rank.
 */
export function filterPaletteCommands(commands: PaletteCommand[], query: string): PaletteCommand[] {
  const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (terms.length === 0) return commands;
  const matches = commands.filter((command) => {
    const haystack = commandHaystack(command);
    return terms.every((term) => haystack.includes(term));
  });
  const phrase = terms.join(" ");
  return matches
    .map((command, index) => {
      const label = command.label.toLowerCase();
      const rank = label.startsWith(phrase) ? 0 : label.includes(phrase) ? 1 : 2;
      return { command, rank, index };
    })
    .sort((a, b) => (a.rank - b.rank) || (a.index - b.index))
    .map((entry) => entry.command);
}

/** Groups in first-appearance order, so the list keeps the author's sequence. */
export function groupPaletteCommands(commands: PaletteCommand[]): Array<{ group: string; commands: PaletteCommand[] }> {
  const groups: Array<{ group: string; commands: PaletteCommand[] }> = [];
  for (const command of commands) {
    const existing = groups.find((entry) => entry.group === command.group);
    if (existing) existing.commands.push(command);
    else groups.push({ group: command.group, commands: [command] });
  }
  return groups;
}

export function paletteEmptyMessage(query: string): string {
  const trimmed = query.trim();
  return trimmed
    ? `No command matches "${trimmed}". Try a shorter word, such as scan, project or backup.`
    : "No commands are available right now.";
}
