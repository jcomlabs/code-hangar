import type { CliShortcutState, CliToolOption } from "./types";

// Words for the "open a tool here" shortcut. The tool is the person's own program: Code Hangar
// starts it in the project's folder and stops there. Nothing here may promise that Code Hangar
// watches, captures, stops or undoes what the tool does, and nothing may call the tool "safe".
// What the button and its picker say and allow is in cliShortcutPicker.ts.
export const CLI_SHORTCUT_COPY = {
  /** The main button, before the project has chosen anything. */
  addFirst: "Choose a command-line tool…",
  /** The caret next to the main button. */
  more: "Other command-line tools",
  /** What the caret menu's last entry says. */
  manage: "Choose command-line tools…",
  /** Looking for tools again after installing one. */
  lookAgain: "Look again",
  /** The picker's own title. */
  pickerTitle: "Command-line tools for this project",
  /** The picker's explanation. */
  pickerIntro: "Windows asks the first time each tool opens here, and again when it updates. Ticking a tool installs nothing.",
  /** The field for a tool Code Hangar does not know. */
  customLabel: "Add a tool by its command name",
  customHelp: "Type just the name you would type in a command prompt, such as mytool. No folders, no arguments. Code Hangar can't check what a name it doesn't know does.",
  customAdd: "Add",
  /** Shown when a chosen tool is not on this PC. */
  notFound: "not found on this PC",
  /** Shown while the tools are being looked for. */
  loading: "Looking for the tools on this PC…",
  /** Shown when the app finds none of the tools it knows. */
  noneFound: "None of the tools Code Hangar knows is installed where it can find it. You can still add one by its command name, and its own window will say what it finds.",
  /** The refusal when a project has nothing to open. */
  refused: "This project has no command-line tool yet. Choose one with Choose a command-line tool… on the project's page, then open it. Nothing was opened.",
  /** What the status line says after a change. */
  changed: "The command-line tools this project opens are saved. Nothing was started.",
  /** The line above the list of tools this project already opens. */
  chosenTitle: "This project opens"
} as const;

/** The same promise for the right-click item on a project, which names the project too. */
export function cliShortcutProjectHelp(projectName: string, chosenLabel: string | null): string {
  if (!chosenLabel) return CLI_SHORTCUT_COPY.refused;
  return `Opens ${chosenLabel} in a command prompt that is already inside ${projectName}'s folder. The first time, and again after it updates, Windows asks you to confirm (No is selected by default); No opens nothing. ${chosenLabel} is your own program: what it does next is up to it.`;
}

/** What the status line says once a tool's window has been asked for. */
export function cliShortcutStatus(label: string): string {
  return `Opening ${label} in this project's folder.`;
}

/** The tool the main button starts, or null when the project has none. */
export function cliShortcutPrimary(state: CliShortcutState | null): CliToolOption | null {
  if (!state?.primaryId) return null;
  return state.chosen.find((option) => option.id === state.primaryId) ?? null;
}

