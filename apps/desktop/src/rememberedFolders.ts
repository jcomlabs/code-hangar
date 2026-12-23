// The folder last used in each folder picker (by the picker's place), and the one open in
// Explorer, so each opens where the person left it. A folder's name can say who a client
// is, so they're kept in the encrypted project list, never in the window's own storage.
// A convenience only: when they can't be read, Windows' own starting folder is used.

export interface RememberedFoldersStore {
  read: () => Promise<string>;
  save: (foldersJson: string) => Promise<void>;
}

/** Explorer's open folder. */
export const EXPLORER_PLACE = "explorer";

/** Where earlier versions kept them, unencrypted. */
const LEGACY_KEYS = ["codehangar:picked-folders", "codehangar.explorer.path"];
const MAX_PLACES = 32;

let folders = new Map<string, string>();
let store: RememberedFoldersStore | null = null;
let saving: Promise<void> = Promise.resolve();
let finishLoading: () => void = () => undefined;
let loading = new Promise<void>((resolve) => { finishLoading = resolve; });

function parse(raw: string): Map<string, string> {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return new Map();
    return new Map(Object.entries(parsed as Record<string, unknown>).filter((entry): entry is [string, string] => typeof entry[1] === "string"));
  } catch {
    return new Map();
  }
}

/** Read them once the encrypted list is open, and erase the old unencrypted copies. */
export async function loadRememberedFolders(from: RememberedFoldersStore, old: Pick<Storage, "removeItem"> | null): Promise<void> {
  for (const key of LEGACY_KEYS) {
    try {
      old?.removeItem(key);
    } catch {
      // Storage refused: there is nothing of ours in it.
    }
  }
  store = from;
  try {
    // What was used while they were being read is newer.
    folders = new Map([...parse(await from.read()), ...folders]);
  } catch {
    // They start empty.
  }
  finishLoading();
}

/** Settles once [`loadRememberedFolders`] finished. */
export function rememberedFoldersLoaded(): Promise<void> {
  return loading;
}

export function lastFolder(place: string): string | undefined {
  return folders.get(place);
}

export function rememberFolder(place: string, folder: string | null): void {
  folders.delete(place);
  if (folder) folders.set(place, folder);
  while (folders.size > MAX_PLACES) folders.delete(folders.keys().next().value as string);
  saving = Promise.all([saving, loading])
    .then(() => store?.save(JSON.stringify(Object.fromEntries(folders))))
    .catch(() => undefined);
}

/** For tests: as the app starts. */
export function resetRememberedFolders(): void {
  folders = new Map();
  store = null;
  saving = Promise.resolve();
  loading = new Promise<void>((resolve) => { finishLoading = resolve; });
}

/** For tests: settles once what was remembered is saved. */
export function rememberedFoldersSaved(): Promise<void> {
  return saving;
}
