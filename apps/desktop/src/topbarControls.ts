// Words for two top-bar controls, kept apart so a test can pin them
// (first-use review, 27 Nov 2026).

/**
 * The view switch reads as one switch: "Detailed view", off in Simple view and
 * on in Detailed view. It used to say "Simple" beside a switch that looked off
 * while Simple view was on, which read backwards.
 */
export const DETAILED_VIEW_SWITCH_LABEL = "Detailed view";

export function detailedViewSwitchHelp(detailed: boolean): string {
  return detailed
    ? "Detailed view is on: extra numbers, filters and raw records are shown. Turn it off for the main steps only; no safety rule changes."
    : "Detailed view is off, so only the main steps show. Turn it on for extra numbers, filters and raw records; no safety rule changes.";
}

/** The keyboard icon opens the command list, so its help starts by saying so. */
export const COMMANDS_BUTTON_HELP = "Opens the command list (Ctrl+K): find any action by name, such as scan, backup or settings, and see keyboard shortcuts.";
