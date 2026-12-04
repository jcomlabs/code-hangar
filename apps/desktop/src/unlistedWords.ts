// Review & clean › Delete: folders the scan keeps as one item (node_modules,
// target, .venv, .git and the like). Product contract: "tudo deve
// poder ser apagável, desde que devidamente assinalado e avisado", so they can
// be deleted when the person ticks them, with plain warnings first. Owner
// decision of 2 Oct 2026: the shared caches other programs use have their own
// tick too, with the list it covers and a warning that those programs download
// the files again. Both editions (no AI words). Loaded only with the Delete
// dialog.

import type { DeleteCheck, DeleteCheckPhase, DeleteUnlistedFolder, MutationProgress, OperationPlan, UnlistedInclude } from "./types";
import { formatBytes } from "./ui";

export type UnlistedKind = DeleteUnlistedFolder["kind"];
/** The tick a folder belongs to: its kind, or the shared caches' own tick. */
export type UnlistedTickKind = UnlistedKind | "caches";

/** The same rule as the backend (unlisted.rs): .ssh never, .git its own tick, the rest rebuildable. */
export function unlistedKind(path: string): UnlistedKind {
  const parts = path.split(/[\\/]/).filter(Boolean).map((part) => part.toLowerCase());
  if (parts.includes(".ssh")) return "never";
  return parts[parts.length - 1] === ".git" ? "git" : "rebuildable";
}

/**
 * The cache-folder names the backend counts (unlisted.rs `is_inside_cache_folder`),
 * spelled the same way so the tick's list and what ticking it lists can never
 * disagree. Only genuine cache-folder names count: the size accounting also
 * names packages such as transformers or torch/hub, which inside a project are
 * the project's own.
 */
const SHARED_CACHE_MARKERS = ["/.cache/", "/npm-cache/", "/.npm/", "/.pnpm-store/", "/pnpm/store/", "/.cargo/registry/", "/.cargo/git/", "/pip/cache/", "/uv/cache/", "/go/pkg/mod/", "/.ollama/models/"];

/** Whether a folder kept as one item is a shared cache other programs use. */
export function isSharedCachePath(path: string): boolean {
  const normalized = `/${path.replace(/\\/g, "/").replace(/^\/+|\/+$/g, "").toLowerCase()}/`;
  return SHARED_CACHE_MARKERS.some((marker) => normalized.includes(marker));
}

/** The tick a folder kept as one item is listed by. */
export function unlistedTickKind(path: string): UnlistedTickKind {
  const kind = unlistedKind(path);
  return kind === "rebuildable" && isSharedCachePath(path) ? "caches" : kind;
}

export const NO_UNLISTED: UnlistedInclude = { rebuildable: false, git: false, caches: false, private: false, protected: false };

export interface UnlistedGroup {
  kind: UnlistedTickKind;
  folders: DeleteUnlistedFolder[];
}

/**
 * Every folder of the check kept as one item, by kind. The check's own list
 * when it has one (it has sizes and what listing found), otherwise the plan's
 * paths (at most 20), so the choice shows even when a check was refused.
 */
export function unlistedGroups(plan: OperationPlan, check: DeleteCheck | null): UnlistedGroup[] {
  const fromCheck = check?.unlisted ?? [];
  const folders: DeleteUnlistedFolder[] = fromCheck.length > 0
    ? fromCheck
    : (plan.mutationScope?.unlistedFolderPaths ?? []).map((path) => ({
      path: path.replace(/\//g, "\\"),
      kind: unlistedKind(path),
      scannedBytes: null,
      included: false,
      unreadable: false,
      files: 0,
      bytes: 0,
      links: 0
    }));
  // A shared cache is its own tick whatever kind the backend named it.
  const tickKind = (folder: DeleteUnlistedFolder): UnlistedTickKind =>
    folder.kind === "rebuildable" ? unlistedTickKind(folder.path) : folder.kind;
  const groups: UnlistedGroup[] = [];
  for (const kind of ["rebuildable", "caches", "git", "never"] as const) {
    const inKind = folders.filter((folder) => tickKind(folder) === kind);
    if (inKind.length > 0) groups.push({ kind, folders: inKind });
  }
  return groups;
}

function names(paths: string[]): string {
  if (paths.length <= 1) return paths[0] ?? "";
  return `${paths.slice(0, -1).join(", ")} and ${paths[paths.length - 1]}`;
}

function counted(count: number, one: string, many = `${one}s`): string {
  return `${count.toLocaleString()} ${count === 1 ? one : many}`;
}

/** "node_modules (about 120 MB)", with the size the scan measured when it did. */
function sized(folders: DeleteUnlistedFolder[]): string {
  return names(folders.map((folder) => (folder.scannedBytes ? `${folder.path} (${formatBytes(folder.scannedBytes)})` : folder.path)));
}

export const UNLISTED_TITLE = "Folders kept as one item";

export const REBUILDABLE_LABEL = "Include package and build folders";
export const GIT_LABEL = "Include the Git history";
export const CACHES_LABEL = "Include shared caches";

/** The usual tool that rebuilds a folder, by its own name. */
const REBUILT_BY: Record<string, string> = {
  node_modules: "npm install",
  bower_components: "bower install",
  ".pnpm": "pnpm install",
  target: "cargo build",
  ".venv": "pip install",
  venv: "pip install",
  "site-packages": "pip install",
  ".gradle": "gradle build",
  ".next": "next build",
  ".nuxt": "nuxt build",
  ".svelte-kit": "the SvelteKit build"
};

/** "npm install rebuilds node_modules": the examples for the folders here, at most two. */
function rebuiltExamples(folders: DeleteUnlistedFolder[]): string {
  const seen = new Set<string>();
  const examples: string[] = [];
  for (const folder of folders) {
    const name = folder.path.split(/[\\/]/).filter(Boolean).pop() ?? "";
    const tool = REBUILT_BY[name.toLowerCase()];
    if (!tool || seen.has(name.toLowerCase())) continue;
    seen.add(name.toLowerCase());
    examples.push(`${tool} rebuilds ${name}`);
    if (examples.length === 2) break;
  }
  return examples.length > 0 ? `For example, ${names(examples)}.` : "For example, a build or an install rebuilds them.";
}

export function rebuildableLine(folders: DeleteUnlistedFolder[]): string {
  const one = folders.length === 1;
  return `${sized(folders)} ${one ? "is a folder" : "are folders"} that tools usually rebuild. ${rebuiltExamples(folders)} Code Hangar lists ${one ? "its" : "their"} files only if you include ${one ? "it" : "them"}.`;
}

export const REBUILDABLE_HELP = "Lists these folders now and checks each file inside them, like any other file. Links inside them stay. Nothing is deleted until you confirm.";

/**
 * Product contract: the shared caches other programs use have
 * their own tick, and the warning says plainly what ticking it means.
 */
export function cachesWarning(folders: DeleteUnlistedFolder[]): string {
  const one = folders.length === 1;
  return `${sized(folders)} ${one ? "is a cache folder" : "are cache folders"} other programs use. They download the files again the next time they need them, so include ${one ? "it" : "them"} only if you need the space now.`;
}

export const CACHES_HELP = "Lists these cache folders now and checks each file inside them, like any other file. Other programs use them and download the files again the next time they need them. Its own tick, off by default.";

export function gitWarning(folders: DeleteUnlistedFolder[]): string {
  const one = folders.length === 1;
  return `${sized(folders)} ${one ? "holds" : "hold"} this project's Git history: every commit, branch and change. No tool rebuilds it. Include it only if the history is saved elsewhere, for example pushed to GitHub.`;
}

export const GIT_HELP = "Lists the Git history folder now and checks each file in it. Deleting it loses the project's history on this PC. Its own tick, off by default.";

/** The title over the private and protected ticks. */
export const KEPT_FILES_TITLE = "Private and protected files";

export const PRIVATE_LABEL = "Delete the private files too";

/**
 * Product contract: a project can be cleaned completely. Its own private files
 * (credentials) have their own tick, and the warning says what they hold and
 * that a backup keeps a copy of them. `.ssh` and files other places use stay.
 */
export function privateWarning(count: number, examples: string[]): string {
  const files = count === 1 ? "private file stays" : "private files stay";
  const named = examples.length > 0 ? ` (${examples.slice(0, 4).join(", ")})` : "";
  return `${count} ${files}${named}: they hold passwords, keys or other credentials. Tick to delete them too. With Back up, then delete, the backup holds a copy of them, so keep it somewhere safe. .ssh folders always stay.`;
}

export const PRIVATE_HELP = "Lets the delete take this project's own private files (.env, key files, credentials) too. Files other projects use, and .ssh folders, always stay. Its own tick, off by default.";

export const PROTECTED_LABEL = "Delete the protected files too";

export function protectedWarning(count: number, examples: string[]): string {
  const files = count === 1 ? "protected file stays" : "protected files stay";
  const named = examples.length > 0 ? ` (${examples.slice(0, 4).join(", ")})` : "";
  return `${count} ${files}${named}: settings written by hand that no tool rebuilds. Tick to delete them too. Git history has its own tick.`;
}

export const PROTECTED_HELP = "Lets the delete take this project's own protected files (settings written by hand) too. Git history has its own tick; .ssh folders always stay. Off by default.";

export function neverLine(folders: DeleteUnlistedFolder[]): string {
  return `${names(folders.map((folder) => folder.path))} ${folders.length === 1 ? "holds" : "hold"} keys and always ${folders.length === 1 ? "stays" : "stay"}.`;
}

/**
 * What listing found in the ticked folders, once the check ran with them. Null
 * before. Every file found and the ones that can go are told apart, and it
 * says "checked each one" only when every file was read now (not for the
 * counts before a backup).
 */
export function listedLine(folders: DeleteUnlistedFolder[]): string | null {
  const listed = folders.filter((folder) => folder.included);
  if (listed.length === 0) return null;
  const files = listed.reduce((sum, folder) => sum + folder.files, 0);
  const foundBytes = listed.reduce((sum, folder) => sum + (folder.foundBytes ?? folder.bytes), 0);
  const eligible = listed.reduce((sum, folder) => sum + (folder.eligibleFiles ?? folder.files), 0);
  const eligibleBytes = listed.reduce((sum, folder) => sum + folder.bytes, 0);
  const links = listed.reduce((sum, folder) => sum + folder.links, 0);
  const inspected = listed.every((folder) => folder.inspected !== false);
  const staying = files - eligible;
  const split = staying > 0
    ? `; ${eligible.toLocaleString()} (${formatBytes(eligibleBytes)}) can be deleted and ${staying.toLocaleString()} ${staying === 1 ? "stays" : "stay"}`
    : "";
  const found = inspected
    ? `Code Hangar found ${counted(files, "file")} (${formatBytes(foundBytes)}) inside and checked each one${split}.`
    : `Code Hangar found ${counted(files, "file")} (${formatBytes(foundBytes)}) inside${split}. Each one is checked before anything is deleted.`;
  return links > 0
    ? `${found} ${counted(links, "link")} inside ${links === 1 ? "stays" : "stay"}: Code Hangar never follows or deletes a link.`
    : found;
}

/** The size of the ticked folders' files that can go, for the backup's space check. */
export function tickedUnlistedBytes(check: DeleteCheck | null): number {
  return (check?.unlisted ?? []).filter((folder) => folder.included).reduce((sum, folder) => sum + folder.bytes, 0);
}

/** Ticked folders that stay whole anyway: shared caches, folders overlapping another project, and folders holding their own Git history. Null when none. */
export function keptWholeLine(folders: DeleteUnlistedFolder[]): string | null {
  const lines: string[] = [];
  const caches = folders.filter((folder) => folder.keptWhole === "sharedCache");
  if (caches.length > 0) {
    const one = caches.length === 1;
    lines.push(`${names(caches.map((folder) => folder.path))} ${one ? "is a shared cache" : "are shared caches"} used by other programs, so ${one ? "it stays" : "they stay"} as one item and nothing in ${one ? "it" : "them"} is deleted.`);
  }
  const others = folders.filter((folder) => folder.keptWhole === "otherProject");
  if (others.length > 0) {
    const one = others.length === 1;
    lines.push(`${names(others.map((folder) => folder.path))} ${one ? "holds" : "hold"} another project in Code Hangar's list, or ${one ? "is" : "are"} inside one, so ${one ? "it stays" : "they stay"} as one item and nothing in ${one ? "it" : "them"} is deleted.`);
  }
  const repos = folders.filter((folder) => folder.keptWhole === "gitRepo");
  if (repos.length > 0) {
    const one = repos.length === 1;
    lines.push(`${names(repos.map((folder) => folder.path))} ${one ? "holds" : "hold"} a folder with its own Git history, such as a project copied in by hand that may have changes saved nowhere else, so ${one ? "it stays" : "they stay"} as one item and nothing in ${one ? "it" : "them"} is deleted.`);
  }
  return lines.length > 0 ? lines.join(" ") : null;
}

/** Folders Code Hangar couldn't list completely: they stay whole. Null when none. */
export function unreadableLine(folders: DeleteUnlistedFolder[]): string | null {
  const unreadable = folders.filter((folder) => folder.unreadable);
  if (unreadable.length === 0) return null;
  const one = unreadable.length === 1;
  return `Code Hangar couldn't read everything inside ${names(unreadable.map((folder) => folder.path))}, so ${one ? "it stays" : "they stay"} as one item and nothing in ${one ? "it" : "them"} is deleted.`;
}

// ---------------------------------------------------------------------------
// While a check lists ticked folders. The backend reports each step like a backup's (mutation_progress_status).
// ---------------------------------------------------------------------------

const CHECK_PHASES: readonly DeleteCheckPhase[] = ["listing", "checking", "rechecking"];

/** A progress report from a Delete check listing ticked folders (not a backup, move or delete). */
export function isCheckProgress(progress: MutationProgress | null | undefined): progress is MutationProgress {
  return Boolean(progress && CHECK_PHASES.includes(progress.phase as DeleteCheckPhase));
}

/**
 * Line 1 of the check's progress: "Listing node_modules… 12,340 files",
 * "Checking files… 3,100 of 12,340", then every file of the list read again.
 * `countsOnly`: the check before Back up, then delete makes its backup, which
 * counts the files without reading them.
 */
export function checkProgressTitle(progress: MutationProgress, countsOnly = false): string {
  if (progress.cancelling) return "Stopping the check…";
  const of = `${progress.doneItems.toLocaleString()} of ${progress.totalItems.toLocaleString()}`;
  switch (progress.phase) {
    case "listing":
      return `Listing ${progress.current || "the folders"}… ${counted(progress.doneItems, "file")}`;
    case "checking": {
      const verb = countsOnly ? "Counting files…" : "Checking files…";
      return progress.totalItems > 0 ? `${verb} ${of}` : verb;
    }
    default:
      return progress.totalItems > 0 && progress.doneItems < progress.totalItems
        ? `Making sure no file changed… ${of}`
        : "Finishing the check…";
  }
}

/** 0–100 for the bar; null while listing, when the total isn't known yet. */
export function checkProgressPercent(progress: MutationProgress): number | null {
  if (progress.phase === "listing" || progress.totalItems <= 0) return null;
  return Math.max(0, Math.min(100, Math.round((progress.doneItems / progress.totalItems) * 100)));
}

/** Line 3: what Stop keeps. */
export const CHECK_PROGRESS_NOTE = "Checking changes nothing. Stop keeps every file where it is.";
export const CHECK_STOPPING_NOTE = "It stops after the file it's reading now. Nothing is deleted.";
export const CHECK_STOP_HELP = "Stops the check after the file it's reading now. Nothing is deleted, and Code Hangar keeps no list from it.";

/**
 * The same steps when Back up, then delete lists the ticked folders before it
 * copies anything: "Step 1 of 2 · Listing node_modules… 12,340 files".
 */
export function backupListingTitle(progress: MutationProgress): string {
  return progress.cancelling ? "Stopping the backup…" : `Step 1 of 2 · ${checkProgressTitle(progress)}`;
}
export const BACKUP_LISTING_NOTE = "Nothing is copied yet. Stop keeps every file where it is.";
export const BACKUP_LISTING_STOPPING_NOTE = "It stops after the file it's reading now. Nothing is copied or deleted.";
export const BACKUP_LISTING_STOP_HELP = "Stops the backup before anything is copied. Nothing is copied or deleted.";
/** The line after Stop (the backend's own sentence for a stopped check). */
export const CHECK_STOPPED = "Stopped. Nothing was checked or deleted.";

/** The check was stopped by the person: nothing from it was kept. */
export function isStoppedCheck(check: DeleteCheck | null | undefined): boolean {
  return check?.blocker?.code === "stopped";
}

/**
 * Why nothing can be deleted yet when the only files are inside folders kept
 * as one item that aren't ticked. Null when that isn't the reason.
 */
export function includeFirstReason(groups: UnlistedGroup[], include: UnlistedInclude): string | null {
  const waiting = groups.filter((group) => (group.kind === "rebuildable" && !include.rebuildable) || (group.kind === "caches" && !include.caches) || (group.kind === "git" && !include.git));
  if (waiting.length === 0) return null;
  return `Nothing is in the list yet. To delete what's inside ${names(waiting.flatMap((group) => group.folders.map((folder) => folder.path)))}, include it below.`;
}
