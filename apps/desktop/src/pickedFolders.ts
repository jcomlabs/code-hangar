// The folder last chosen in each folder picker, by the picker's title, so each one
// opens where the person last used it. A per-viewer convenience: if storage is
// refused or empty, Windows' own starting folder is used.

const STORAGE_KEY = "codehangar:picked-folders";

function readAll(): Record<string, string> {
  try {
    const parsed: unknown = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? "{}");
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    return Object.fromEntries(
      Object.entries(parsed as Record<string, unknown>).filter((entry): entry is [string, string] => typeof entry[1] === "string")
    );
  } catch {
    return {};
  }
}

export function lastPickedFolder(title: string): string | undefined {
  return readAll()[title];
}

export function rememberPickedFolder(title: string, folder: string): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ ...readAll(), [title]: folder }));
  } catch {
    // Storage refused: the picker simply opens where Windows chooses.
  }
}
