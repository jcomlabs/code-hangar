// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { backUpForDelete, includesUnlisted, reviewDeleteDepsFromApi, type ReviewDeleteApi, type ReviewDeleteDeps } from "../reviewDeleteFlow";
import type { DeleteCheck, DeleteUnlistedFolder, OperationPlan, ReviewDeleteMode, UnlistedInclude } from "../types";
import {
  gitWarning,
  includeFirstReason,
  isSharedCachePath,
  keptWholeLine,
  listedLine,
  neverLine,
  rebuildableLine,
  tickedUnlistedBytes,
  unlistedGroups,
  unlistedKind,
  unlistedTickKind,
  unreadableLine
} from "../unlistedWords";
import { DeleteFilesDialog } from "../views/DeleteFilesDialog";

// Review & clean › Delete: folders the scan keeps as one item . The dialog
// offers them with plain warnings: package and build folders on one tick, the Git history on
// its own, .ssh never. Both off by default. The backend lists them (unlisted.rs).

const dialogSource = readFileSync(new URL("../views/DeleteFilesDialog.tsx", import.meta.url), "utf8") as string;

const OWN_AI = ["AI", "Second opinion", "second opinion", "Jev", "General AI"];

function folder(path: string, extra: Partial<DeleteUnlistedFolder> = {}): DeleteUnlistedFolder {
  return { path, kind: unlistedKind(path), scannedBytes: null, included: false, unreadable: false, files: 0, bytes: 0, links: 0, ...extra };
}

const scope = (paths: string[]) => ({
  fileCount: 2, fileBytes: 38, protectedFileCount: 0, protectedFileBytes: 0,
  retainedCount: paths.length, retainedPaths: paths, unlistedFolderCount: paths.length, unlistedFolderPaths: paths, linkCount: 0
});

const plan = (paths: string[]) => ({
  planId: "preview-3-1",
  target: { nodeId: 3, kind: "project", displayName: "app", path: "C:\\Temp\\app" },
  mutationScope: scope(paths)
}) as unknown as OperationPlan;

function check(mode: ReviewDeleteMode, extra: Partial<DeleteCheck> = {}): DeleteCheck {
  return {
    previewId: null,
    digest: null,
    mode,
    expiresAt: null,
    needsBackup: mode === "backupThenDelete",
    ready: { files: 2, folders: 1, bytes: 38, items: 2 },
    kept: [],
    drives: [{ drive: "C:", freedBytes: 38, recycleBin: { state: "fits" } }],
    folderWouldEmpty: false,
    backup: null,
    blocker: null,
    stayingLinks: [],
    stayingLinksTotal: 0,
    linkHold: null,
    ...extra
  } as DeleteCheck;
}

const never = () => new Promise<never>(() => undefined);
const deps: ReviewDeleteDeps = {
  check: never, confirm: never, start: never, pickFolder: never, backupFolderCheck: never, issueBackupToken: never, backupStart: never
};

function render(paths: string[], initial: DeleteCheck) {
  return renderToStaticMarkup(createElement(DeleteFilesDialog, {
    plan: plan(paths),
    target: { name: "app", kind: "project", path: "C:\\Temp\\app" },
    deps,
    progress: null,
    onStop: () => undefined,
    onClose: () => undefined,
    onFinished: () => undefined,
    initialChecks: { backupThenDelete: initial }
  }));
}

describe("the kinds of folders kept as one item", () => {
  it("follows the backend's rule: .ssh never, .git on its own, the rest rebuildable", () => {
    expect(unlistedKind("node_modules")).toBe("rebuildable");
    expect(unlistedKind("web/target")).toBe("rebuildable");
    expect(unlistedKind(".git")).toBe("git");
    expect(unlistedKind("sub\\.GIT")).toBe("git");
    expect(unlistedKind("home\\.ssh")).toBe("never");
    // The shared caches other programs use have their own tick , by the backend's own cache-folder names.
    for (const cache of [".cache", "web/.cache", "node_modules/.cache", "node_modules\\.cache", ".npm", "x/.pnpm-store", "x/.cargo/registry", "x/pip/cache", "x/uv/cache", "x/go/pkg/mod", "x/.ollama/models"]) {
      expect(isSharedCachePath(cache), cache).toBe(true);
      expect(unlistedTickKind(cache), cache).toBe("caches");
    }
    for (const own of ["node_modules", "target", ".venv", "transformers", "site-packages/torch/hub", ".git", "home/.ssh"]) {
      expect(isSharedCachePath(own), own).toBe(false);
    }
    expect(unlistedTickKind("node_modules")).toBe("rebuildable");
    expect(unlistedTickKind(".git")).toBe("git");
    expect(unlistedTickKind("home\\.ssh")).toBe("never");
    expect(includesUnlisted(undefined)).toBe(false);
    expect(includesUnlisted({ rebuildable: false, git: false, caches: false })).toBe(false);
    expect(includesUnlisted({ rebuildable: false, git: true, caches: false })).toBe(true);
    expect(includesUnlisted({ rebuildable: false, git: false, caches: true })).toBe(true);
  });

  it("groups the check's folders, or the plan's paths when a check has none", () => {
    const groups = unlistedGroups(plan(["node_modules", ".git", ".ssh", "target"]), null);
    expect(groups.map((group) => [group.kind, group.folders.map((one) => one.path)])).toEqual([
      ["rebuildable", ["node_modules", "target"]],
      ["git", [".git"]],
      ["never", [".ssh"]]
    ]);
    const fromCheck = unlistedGroups(plan(["node_modules"]), check("noBackup", { unlisted: [folder("node_modules", { included: true, files: 10 })] }));
    expect(fromCheck[0].folders[0].files).toBe(10);
  });
});

describe("the words", () => {
  it("names the tool that rebuilds each folder, with the size the scan measured", () => {
    expect(rebuildableLine([folder("node_modules", { scannedBytes: 1024 * 1024 })])).toBe(
      "node_modules (1.0 MB) is a folder that tools usually rebuild. For example, npm install rebuilds node_modules. Code Hangar lists its files only if you include it."
    );
    expect(rebuildableLine([folder("node_modules"), folder("target"), folder("dist")])).toBe(
      "node_modules, target and dist are folders that tools usually rebuild. For example, npm install rebuilds node_modules and cargo build rebuilds target. Code Hangar lists their files only if you include them."
    );
    expect(rebuildableLine([folder("dist")])).toContain("For example, a build or an install rebuilds them.");
  });

  it("warns plainly that the Git history can't be rebuilt", () => {
    expect(gitWarning([folder(".git")])).toBe(
      ".git holds this project's Git history: every commit, branch and change. No tool rebuilds it. Include it only if the history is saved elsewhere, for example pushed to GitHub."
    );
    expect(neverLine([folder(".ssh")])).toBe(".ssh holds keys and always stays.");
  });

  it("says what listing found, and what couldn't be read", () => {
    expect(listedLine([folder("node_modules")])).toBeNull();
    expect(listedLine([folder("node_modules", { included: true, files: 10, bytes: 2048, links: 1 })])).toBe(
      "Code Hangar found 10 files (2.0 KB) inside and checked each one. 1 link inside stays: Code Hangar never follows or deletes a link."
    );
    expect(unreadableLine([folder("target", { unreadable: true })])).toBe(
      "Code Hangar couldn't read everything inside target, so it stays as one item and nothing in it is deleted."
    );
    const groups = unlistedGroups(plan(["node_modules", ".git"]), null);
    expect(includeFirstReason(groups, { rebuildable: false, git: false, caches: false })).toBe(
      "Nothing is in the list yet. To delete what's inside node_modules and .git, include it below."
    );
    expect(includeFirstReason(groups, { rebuildable: true, git: true, caches: false })).toBeNull();
    // The shared caches are their own tick, and are named like the others.
    const withCache = unlistedGroups(plan(["node_modules", ".cache", ".git"]), null);
    expect(withCache.map((group) => [group.kind, group.folders.map((one) => one.path)])).toEqual([
      ["rebuildable", ["node_modules"]],
      ["caches", [".cache"]],
      ["git", [".git"]]
    ]);
    expect(includeFirstReason(withCache, { rebuildable: true, git: true, caches: false })).toBe(
      "Nothing is in the list yet. To delete what's inside .cache, include it below."
    );
    expect(includeFirstReason(withCache, { rebuildable: true, git: true, caches: true })).toBeNull();
  });

  it("tells found from deletable, and says 'checked' only when each file was read now", () => {
    // Counts only (before the backup): nothing was read yet, and it says so.
    expect(listedLine([folder("node_modules", { included: true, inspected: false, files: 10, foundBytes: 2048, eligibleFiles: 10, bytes: 2048 })])).toBe(
      "Code Hangar found 10 files (2.0 KB) inside. Each one is checked before anything is deleted."
    );
    // Private or shared files found inside stay: the two counts differ.
    expect(listedLine([folder("node_modules", { included: true, inspected: true, files: 12, foundBytes: 3072, eligibleFiles: 10, bytes: 2048 })])).toBe(
      "Code Hangar found 12 files (3.0 KB) inside and checked each one; 10 (2.0 KB) can be deleted and 2 stay."
    );
    expect(listedLine([folder("node_modules", { included: true, inspected: false, files: 3, foundBytes: 30, eligibleFiles: 2, bytes: 20 })])).toBe(
      "Code Hangar found 3 files (30 B) inside; 2 (20 B) can be deleted and 1 stays. Each one is checked before anything is deleted."
    );
  });

  it("names ticked folders that stay whole: shared caches and other projects", () => {
    expect(keptWholeLine([folder(".cache", { keptWhole: "sharedCache" })])).toBe(
      ".cache is a shared cache used by other programs, so it stays as one item and nothing in it is deleted."
    );
    expect(keptWholeLine([folder("node_modules", { keptWhole: "otherProject" }), folder("target", { keptWhole: "otherProject" })])).toBe(
      "node_modules and target hold another project in Code Hangar's list, or are inside one, so they stay as one item and nothing in them is deleted."
    );
    // Second adversarial pass, F2: a folder with its own Git history inside.
    expect(keptWholeLine([folder(".venv", { keptWhole: "gitRepo" })])).toBe(
      ".venv holds a folder with its own Git history, such as a project copied in by hand that may have changes saved nowhere else, so it stays as one item and nothing in it is deleted."
    );
    expect(keptWholeLine([folder("node_modules", { included: true })])).toBeNull();
    const html = render([".cache"], check("backupThenDelete", { unlisted: [folder(".cache", { keptWhole: "sharedCache" })] }));
    expect(html).toContain(".cache is a shared cache used by other programs");
  });

  it("counts the ticked folders' files in the backup's space check", () => {
    expect(tickedUnlistedBytes(null)).toBe(0);
    expect(tickedUnlistedBytes(check("backupThenDelete", {
      unlisted: [folder("node_modules", { included: true, bytes: 5000 }), folder(".git", { bytes: 900 }), folder("target", { included: true, bytes: 100 })]
    }))).toBe(5100);
  });

  it("carries no AI words: the Local edition shows it too", () => {
    const text = [
      rebuildableLine([folder("node_modules")]), gitWarning([folder(".git")]), neverLine([folder(".ssh")]),
      listedLine([folder("node_modules", { included: true, files: 1 })]) ?? "", unreadableLine([folder("x", { unreadable: true })]) ?? "",
      listedLine([folder("node_modules", { included: true, inspected: false, files: 2, eligibleFiles: 1 })]) ?? "",
      keptWholeLine([folder(".cache", { keptWhole: "sharedCache" }), folder("x", { keptWhole: "otherProject" }), folder("y", { keptWhole: "gitRepo" })]) ?? ""
    ].join(" ");
    for (const word of OWN_AI) expect(new RegExp(`\\b${word}\\b`).test(text), word).toBe(false);
  });
});

describe("the Delete dialog", () => {
  it("shows the Git history apart, with its own tick and a warning, and .ssh as always staying", () => {
    const html = render(["node_modules", ".git", ".ssh"], check("backupThenDelete"));
    // The title carries its hover explanation (<Term>).
    expect(html).toMatch(/<legend><span class="term" tabindex="0" data-help="[^"]+"[^>]*>Folders kept as one item<\/span>/);
    expect(html).toContain('<input type="checkbox"/><span>Include package and build folders</span>');
    expect(html).toContain('<input type="checkbox"/><span>Include the Git history</span>');
    expect(html).toMatch(/class="delete-files-unlisted-group delete-files-danger" role="note">.*No tool rebuilds it\./);
    expect(html).toContain(".ssh holds keys and always stays.");
  });

  it("reports what listing found once the check included them", () => {
    const included = check("backupThenDelete", {
      ready: { files: 12, folders: 3, bytes: 4096, items: 12 },
      unlisted: [folder("node_modules", { included: true, files: 10, bytes: 2048, links: 1 })]
    });
    const html = render(["node_modules"], included);
    expect(html).toContain("Code Hangar found 10 files (2.0 KB) inside and checked each one. 1 link inside stays");
  });

  it("keeps the choice on screen when the ticked folders are too big to check", () => {
    const refused = check("backupThenDelete", {
      ready: { files: 0, folders: 0, bytes: 0, items: 0 },
      blocker: { code: "unlistedTooBig", message: "node_modules holds more than 50,000 files or 4 GB, which is more than Code Hangar checks one by one at once. Nothing was deleted. Untick it, or delete a smaller folder first." }
    });
    const html = render(["node_modules"], refused);
    expect(html).toContain("Untick it, or delete a smaller folder first.");
    expect(html).toContain("Include package and build folders");
  });

  it("says to include a folder first when it holds the only files", () => {
    const empty = check("backupThenDelete", { ready: { files: 0, folders: 0, bytes: 0, items: 0 } });
    const html = render(["node_modules"], empty);
    expect(html).toContain("Nothing is in the list yet. To delete what&#x27;s inside node_modules, include it below.");
  });

  it("checks again with the ticks, drops a passed link hold, and backs up with the same ticks", () => {
    const tick = dialogSource.slice(dialogSource.indexOf("const tick = "), dialogSource.indexOf("const refusedForSize"));
    for (const step of ["setUnlisted(next)", "setPastLinkHold(false)", "setChecks({})", "setAcknowledged(false)"]) expect(tick).toContain(step);
    const runCheck = dialogSource.slice(dialogSource.indexOf("const runCheck"), dialogSource.indexOf("// Each mode reviews its own list"));
    expect(runCheck).toContain("deps.check(plan, forMode, backupId, pastLinkHold, unlisted)");
    expect(dialogSource).toContain("backUpForDelete(deps, plan, destination, allowSameVolume, pastLinkHold, unlisted)");
    // The Second opinion about a link hold is asked about the list with its ticks.
    expect(dialogSource).toContain("{ linkHold, deletePastLink, linksKept, unlisted }");
  });
});

describe("the calls", () => {
  it("sends the ticks to the check and to the delete's own backup, and nothing when none is ticked", async () => {
    const calls: unknown[][] = [];
    const api = {
      mutationDeleteCheck: (...args: unknown[]) => { calls.push(["check", ...args]); return Promise.resolve(check("backupThenDelete")); },
      mutationBackupStart: (...args: unknown[]) => { calls.push(["backup", ...args]); return Promise.resolve({ backupId: 7, verified: true }); },
      mutationTokenIssue: () => Promise.resolve({ token: "t" })
    } as unknown as ReviewDeleteApi;
    const wired = reviewDeleteDepsFromApi(api);
    const ticked: UnlistedInclude = { rebuildable: true, git: false, caches: false };
    const outcome = await backUpForDelete(wired, plan(["node_modules"]), "D:\\Backups", false, false, ticked);
    expect(outcome.kind).toBe("backedUp");
    expect(calls).toEqual([
      ["backup", plan(["node_modules"]), "D:\\Backups", "standard", false, false, "t", "delete", ticked],
      ["check", plan(["node_modules"]), "backupThenDelete", 7, false, ticked]
    ]);
    calls.length = 0;
    await backUpForDelete(wired, plan(["node_modules"]), "D:\\Backups", false, false, { rebuildable: false, git: false, caches: false });
    expect(calls).toEqual([
      ["backup", plan(["node_modules"]), "D:\\Backups", "standard", false, false, "t", "delete"],
      ["check", plan(["node_modules"]), "backupThenDelete", 7]
    ]);
    // The shared caches' own tick travels the same way .
    calls.length = 0;
    const caches: UnlistedInclude = { rebuildable: false, git: false, caches: true };
    await backUpForDelete(wired, plan([".cache"]), "D:\\Backups", false, false, caches);
    expect(calls).toEqual([
      ["backup", plan([".cache"]), "D:\\Backups", "standard", false, false, "t", "delete", caches],
      ["check", plan([".cache"]), "backupThenDelete", 7, false, caches]
    ]);
  });
});
