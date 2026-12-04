// What the project's command-line tool button and its picker say and allow.
// Only those lazy views use these, so they live apart from cliShortcut.ts
// (which the app shell loads at start). The same promise applies: nothing here
// may say Code Hangar watches, captures, stops or undoes what the tool does.
import { CLI_SHORTCUT_COPY, cliShortcutPrimary } from "./cliShortcut";
import type { CliShortcutState, CliToolOption } from "./types";

/** The tool's own tooltip: what happens, and what Code Hangar does not do. */
export function cliShortcutHelp(chosenLabel: string | null): string {
  if (!chosenLabel) {
    return "Choose the command-line tools (such as Claude Code or Codex) this project can open in a command prompt, already inside its folder. Nothing is opened yet.";
  }
  return `Opens ${chosenLabel} in a command prompt that is already inside this project's folder. The first time, and again after it updates, Windows asks you to confirm (No is selected by default); No opens nothing. ${chosenLabel} is your own program: what it does next, including anything on the internet, is up to it.`;
}

/** One row of the picker: a tool that isn't on this PC says so, and can still be chosen. */
export function cliToolOptionLabel(option: Pick<CliToolOption, "label" | "found">): string {
  return option.found ? option.label : `${option.label}: ${CLI_SHORTCUT_COPY.notFound}`;
}

/** What the picker says about a tool more than one program answers to. */
export function cliToolMultipleNote(option: Pick<CliToolOption, "label" | "path">): string {
  return `Installed more than once; Code Hangar starts ${option.path ?? "the first one Windows finds"}.`;
}

/** The project's other tools, in its own order, for the caret menu. */
export function cliShortcutOthers(state: CliShortcutState | null): CliToolOption[] {
  const primary = cliShortcutPrimary(state);
  return (state?.chosen ?? []).filter((option) => option.id !== primary?.id);
}

/** The label of the main button: the tool it will open, or the way to add one. */
export function cliShortcutButtonLabel(state: CliShortcutState | null): string {
  const primary = cliShortcutPrimary(state);
  return primary ? `Open ${primary.label}` : CLI_SHORTCUT_COPY.addFirst;
}

/** True only when there is something to press. */
export function cliShortcutCanOpen(state: CliShortcutState | null, available: boolean, busy: boolean): boolean {
  return available && !busy && cliShortcutPrimary(state) !== null;
}

/** A typed command name is usable only when it is a bare name, never a path or arguments. */
export function cliToolNameIsUsable(name: string): boolean {
  const trimmed = name.trim();
  return trimmed.length > 0
    && trimmed.length <= 32
    && trimmed !== "."
    && trimmed !== ".."
    && /^[A-Za-z0-9._-]+$/.test(trimmed);
}

/** Why a typed name can't be used, in the app's own words. Null when it can. */
export function cliToolNameRefusal(name: string): string | null {
  if (cliToolNameIsUsable(name)) return null;
  return "That isn't a command name Code Hangar can use. Type just the tool's name, with no folders, spaces or punctuation beyond a dot, a dash or an underscore. Nothing was added.";
}
