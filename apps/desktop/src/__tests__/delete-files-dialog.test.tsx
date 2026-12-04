// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { BACKUP_ONLY_LINE, DeleteFilesDialog } from "../views/DeleteFilesDialog";
import type { ReviewDeleteDeps } from "../reviewDeleteFlow";
import type { DeleteCheck, DeleteUnlistedFolder, OperationPlan, RecycleBinDriveState, ReviewDeleteMode } from "../types";
import { CACHES_HELP, NO_UNLISTED, cachesWarning, privateWarning, protectedWarning } from "../unlistedWords";

const dialogSource = readFileSync(new URL("../views/DeleteFilesDialog.tsx", import.meta.url), "utf8") as string;
const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const cssSource = readFileSync(new URL("../views/delete-files.css", import.meta.url), "utf8") as string;

const plan = { planId: "preview-17-1", target: { nodeId: 17, kind: "project", displayName: "Payments API", path: "C:\\Projects\\Payments API" } } as unknown as OperationPlan;
const never = () => new Promise<never>(() => undefined);
const deps: ReviewDeleteDeps = {
  check: never, confirm: never, start: never, pickFolder: never, backupFolderCheck: never, issueBackupToken: never, backupStart: never
};

function check(mode: ReviewDeleteMode, extra: Partial<DeleteCheck> = {}, recycle: RecycleBinDriveState = "fits"): DeleteCheck {
  return {
    previewId: `preview-${mode}`,
    digest: `v2:${"a".repeat(64)}`,
    mode,
    expiresAt: "2099-01-01T00:00:00Z",
    needsBackup: mode === "backupThenDelete",
    ready: { files: 1240, folders: 86, bytes: 2_254_857_830, items: mode === "recycleBin" ? 12 : 1240 },
    kept: [],
    drives: [{ drive: "C:", freedBytes: mode === "recycleBin" ? 0 : 2_254_857_830, recycleBin: { state: recycle, limitBytes: 37 * 1024 ** 3, olderBytes: 3 * 1024 ** 3 } }],
    folderWouldEmpty: true,
    backup: null,
    blocker: null,
    ...extra
  };
}

function render(props: Partial<Parameters<typeof DeleteFilesDialog>[0]> = {}) {
  return renderToStaticMarkup(createElement(DeleteFilesDialog, {
    plan,
    target: { name: "Payments API", kind: "project", path: "C:\\Projects\\Payments API" },
    deps,
    progress: null,
    onStop: () => undefined,
    onClose: () => undefined,
    onFinished: () => undefined,
    ...props
  }));
}

const radios = (html: string) => (html.match(/<input type="radio"[^>]*>/g) ?? []);

describe("Delete dialog: the three ways", () => {
  it("says what it does while the first check runs", () => {
    const html = render();
    expect(html).toContain("Delete files from Payments API?");
    expect(html).toContain("Checking the files… Code Hangar reads each file once to make sure it deletes only what you reviewed.");
  });

  it("offers three ways with Back up, then delete first and chosen", () => {
    const html = render({ initialChecks: { backupThenDelete: check("backupThenDelete") } });
    expect(radios(html)).toHaveLength(3);
    expect(radios(html)[0]).toContain('value="backupThenDelete"');
    expect(radios(html)[0]).toContain("checked");
    expect(html).toContain("Back up, then delete");
    expect(html).toContain("Recommended");
    expect(html).toContain("Send to the Recycle Bin");
    expect(html).toContain("Delete permanently, no backup");
    expect(html).toContain("1,240 files in 86 folders · 2.1 GB · C:\\Projects\\Payments API");
    expect(html).toContain("Frees about 2.1 GB on C: if the backup is on another drive.");
    expect(html).toContain("Next you choose the backup folder, and one Windows question covers the backup and the delete. After every copy is checked, the files are deleted.");
    expect(html).toContain("Choose backup folder…");
    // The originals are deleted and Recovery can't bring them back, so the button looks like the other deletes.
    expect(html).toContain("you copy it from the backup folder yourself: Code Hangar doesn&#x27;t put it back for you.");
    expect(/<button[^>]*>Choose backup folder…<\/button>/.exec(html)?.[0]).toContain('class="danger-button"');
  });

  it("keeps Delete permanently off until the box is ticked, with the backend's count", () => {
    const html = render({ initialMode: "noBackup", initialChecks: { noBackup: check("noBackup") } });
    expect(html).toContain("These 1,240 files will be deleted for good. Code Hangar keeps no copy, they won&#x27;t be in the Recycle Bin, and they can&#x27;t be restored.");
    expect(html).toContain("I understand these files can&#x27;t be recovered");
    const button = /<button[^>]*>Delete 1,240 files permanently<\/button>/.exec(html)?.[0] ?? "";
    expect(button).toContain("disabled");
    expect(button).toContain('data-help="Tick the box above first."');
    expect(html).toContain("Valid for 5 minutes.");
  });

  it("changing the way to delete clears the tick", () => {
    const pickMode = dialogSource.slice(dialogSource.indexOf("const pickMode"), dialogSource.indexOf("const runBackup"));
    expect(pickMode).toContain("setAcknowledged(false)");
    // A re-check after the 5 minutes that changed the number clears it too.
    const recheck = dialogSource.slice(dialogSource.indexOf("const recheck"), dialogSource.indexOf("const pickMode"));
    expect(recheck).toContain("recheckChangeLine(previous, fresh)");
    expect(recheck).toContain("setAcknowledged(false)");
    expect(recheck).toContain("CHECK_EXPIRED_LINE");
    // A plain list is checked again by itself once the 5 minutes are up (one with ticked
    // folders only turns old: delete-unlisted-progress.test.tsx).
    const expiry = dialogSource.slice(dialogSource.indexOf("const checkExpired"), dialogSource.indexOf("const pickMode"));
    expect(expiry).toContain("void recheck();");
    expect(expiry).toContain("window.setTimeout(checkExpired, wait)");
  });

  it("never offers a list the backend already dropped, and a new list needs a new tick", () => {
    // Picking a way drops every cached list that could be confirmed.
    const pickMode = dialogSource.slice(dialogSource.indexOf("const pickMode"), dialogSource.indexOf("const runBackup"));
    expect(pickMode).toContain("setChecks((current) => withoutPassedHolds(checksAfterModeSwitch(current)))");
    // A delete refused because the list is gone clears that way's check.
    const runDelete = dialogSource.slice(dialogSource.indexOf("const runDelete"), dialogSource.indexOf("const title"));
    expect(runDelete).toContain("if (outcome.reviewGone)");
    expect(runDelete).toContain("checksWithout(current, check.mode)");
    expect(runDelete).toContain("targetKind: backupOnly && target.kind === \"project\" ? \"folder\" : target.kind");
    // Any new previewId clears the tick, even when the count is the same.
    expect(dialogSource).toMatch(/useEffect\(\(\) => \{\s*setAcknowledged\(false\);\s*\}, \[activePreviewId\]\);/);
    const recheck = dialogSource.slice(dialogSource.indexOf("const recheck"), dialogSource.indexOf("const pickMode"));
    expect(recheck).toContain("setNote(TICK_AGAIN_LINE)");
  });

  it("disarms the after-backup delete when its backup is unusable", () => {
    const runDelete = dialogSource.slice(dialogSource.indexOf("const runDelete"), dialogSource.indexOf("const title"));
    expect(runDelete).toContain('if (outcome.requiresNewBackup && previousStep.kind === "afterBackup")');
    expect(runDelete).toContain("setAfterBackupCheck(null)");
    expect(runDelete).toContain("setChecks({})");
    expect(runDelete).toContain('setStep({ kind: "choose" })');
    expect(runDelete).toContain("setAcknowledged(false)");
    expect(runDelete).toContain("choose a folder and back up again");
    // The choose step with no cached check starts a fresh read-only check.
    expect(dialogSource).toContain('if (step.kind !== "choose" || checks[mode] || checkError) return;');
    expect(dialogSource).toContain("void runCheck(mode)");
  });

  it("deletes straight after a verified backup, never past a link hold or a stopped check", () => {
    const runBackup = dialogSource.slice(dialogSource.indexOf("const runBackup"), dialogSource.indexOf("const chooseFolder"));
    const stopped = runBackup.indexOf("if (isStoppedCheck(outcome.check))");
    const auto = runBackup.indexOf("await runDelete(outcome.check, afterBackupStep)");
    expect(stopped).toBeGreaterThan(-1);
    expect(auto).toBeGreaterThan(stopped);
    // A stopped check returns before the delete.
    expect(runBackup.slice(stopped, auto)).toContain("return;");
    expect(runBackup).toContain("!pastLinkHold && deleteCheckBlockedReason(outcome.check, false) === null && msUntilCheckExpires(outcome.check, now()) !== 0");
    // A refused delete returns to the after-backup step, not the stale backing-up one.
    expect(dialogSource).toContain("const runDelete = async (check: DeleteCheck, fromStep: Step = step) => {");
  });

  it("offers Send to the Recycle Bin with its own count", () => {
    const html = render({ initialMode: "recycleBin", initialChecks: { recycleBin: check("recycleBin") } });
    expect(html).toContain("Fits in the Recycle Bin on C: (limit 37.0 GB).");
    expect(html).toContain("The space is freed only when the Recycle Bin is emptied.");
    expect(html).toContain("You can restore them from the Recycle Bin until it&#x27;s emptied. Code Hangar keeps no copy.");
    const button = /<button[^>]*>Send 1,240 files to the Recycle Bin<\/button>/.exec(html)?.[0] ?? "";
    expect(button).not.toContain("disabled");
  });

  it("shows every Recycle Bin state's reason and hides the card when it isn't offered", () => {
    const states: RecycleBinDriveState[] = ["tooBig", "off", "removable", "notNtfs", "policyOff", "unknownLimit", "wouldEmptyOlder", "noSafetyFolder", "elevated"];
    for (const state of states) {
      const html = render({ initialMode: "recycleBin", initialChecks: { recycleBin: check("recycleBin", {}, state) } });
      const button = /<button[^>]*>Send 1,240 files to the Recycle Bin<\/button>/.exec(html)?.[0] ?? "";
      expect(button, state).toContain("disabled");
      expect(html, state).toContain('class="delete-files-refusal"');
    }
    const hidden = render({ initialChecks: { backupThenDelete: check("backupThenDelete", {}, "notOffered") } });
    expect(radios(hidden)).toHaveLength(2);
    expect(hidden).not.toContain("Send to the Recycle Bin");
  });

  it("offers only Back up, then delete in a folder outside the projects, with File Explorer for the rest", () => {
    const html = render({ initialMode: "noBackup", backupOnly: true, onShowInFileExplorer: () => undefined, initialChecks: { backupThenDelete: check("backupThenDelete") } });
    expect(radios(html)).toHaveLength(1);
    expect(radios(html)[0]).toContain('value="backupThenDelete"');
    expect(radios(html)[0]).toContain("checked");
    expect(html).toContain(BACKUP_ONLY_LINE.replace(/'/g, "&#x27;"));
    expect(html).toContain(">Show in File Explorer</button>");
    const projects = render({ initialChecks: { backupThenDelete: check("backupThenDelete") } });
    expect(radios(projects)).toHaveLength(3);
    expect(projects).not.toContain("Show in File Explorer");
  });

  it("names what stays, with See which", () => {
    const html = render({
      initialChecks: {
        backupThenDelete: check("backupThenDelete", {
          folderWouldEmpty: false,
          kept: [
            { reason: "private", count: 3, examples: [".env"] },
            { reason: "shared", count: 9, examples: [] },
            { reason: "inUse", count: 2, examples: [] }
          ]
        })
      }
    });
    expect(html).toContain("14 items stay where they are: 3 private files, 9 shared files, 2 in use by another program.");
    expect(html).toContain("See which");
    expect(html).toContain("Because of them, the project folder stays.");
  });

  it("shows a blocker first and deletes nothing", () => {
    const html = render({
      initialMode: "noBackup",
      initialChecks: { noBackup: check("noBackup", { previewId: null, digest: null, ready: { files: 0, folders: 0, bytes: 0, items: 0 }, drives: [], blocker: { code: "linksOrCloud", message: "Code Hangar won't delete this list: it contains 2 links and 1 file synced by OneDrive. Nothing changed." } }) }
    });
    expect(html).toContain("won&#x27;t delete this list");
    expect(html).not.toContain("These 0 files will be deleted");
    const button = /<button[^>]*>Delete 0 files permanently<\/button>/.exec(html)?.[0] ?? "";
    expect(button).toContain("disabled");
  });

  it("gives every button a reason", () => {
    for (const html of [render({ initialChecks: { backupThenDelete: check("backupThenDelete") } }), render({ initialMode: "noBackup", initialChecks: { noBackup: check("noBackup") } })]) {
      for (const tag of html.match(/<button\b[^>]*>/g) ?? []) {
        expect(tag, tag).toMatch(/data-help="[^"]{20,}"/);
      }
    }
  });
});

describe("Delete dialog: the shared caches tick", () => {
  const folder = (path: string, extra: Partial<DeleteUnlistedFolder> = {}): DeleteUnlistedFolder => ({
    path, kind: path.split(/[\\/]/).pop() === ".git" ? "git" : "rebuildable", scannedBytes: null,
    included: false, unreadable: false, files: 0, bytes: 0, links: 0, ...extra
  });
  const folders = [
    folder("node_modules", { scannedBytes: 1024 * 1024 }),
    folder(".cache", { scannedBytes: 2 * 1024 ** 3 }),
    folder(".git")
  ];

  it("offers the third tick, off by default, with the list it covers and the warning", () => {
    const html = render({ initialMode: "noBackup", initialChecks: { noBackup: check("noBackup", { unlisted: folders }) } });
    // The title carries its hover explanation (<Term>).
    expect(html).toMatch(/<legend><span class="term" tabindex="0" data-help="[^"]+"[^>]*>Folders kept as one item<\/span>/);
    expect(html).toContain('<input type="checkbox"/><span>Include package and build folders</span>');
    // The third tick is off until the person ticks it.
    expect(html).toContain('<input type="checkbox"/><span>Include shared caches</span>');
    expect(html).not.toContain('<input type="checkbox" checked=""/><span>Include shared caches</span>');
    // The list it covers, with the size the scan measured, and the warning.
    expect(html).toContain(".cache (2.0 GB) is a cache folder other programs use. They download the files again the next time they need them, so include it only if you need the space now.");
    expect(html).toContain(cachesWarning([folder(".cache", { scannedBytes: 2 * 1024 ** 3 })]));
    expect(html).toContain(`data-help="${CACHES_HELP}"`);
    // The Git history keeps its own red box, and .ssh its own line.
    expect(html).toContain('<input type="checkbox"/><span>Include the Git history</span>');
  });

  it("keeps the caches tick off by default and bound to the caches flag", () => {
    expect(NO_UNLISTED).toEqual({ rebuildable: false, git: false, caches: false, private: false, protected: false });
    expect(dialogSource).toContain("useState<UnlistedInclude>(NO_UNLISTED)");
    expect(dialogSource).toContain("checked={unlisted.caches}");
    expect(dialogSource).toContain("tick({ ...unlisted, caches: event.target.checked })");
    // A new tick is a new list: every way is checked again with it.
    const tick = dialogSource.slice(dialogSource.indexOf("const tick = "), dialogSource.indexOf("const refusedForSize"));
    expect(tick).toContain("setChecks({})");
    expect(dialogSource).toContain("deps.check(plan, forMode, backupId, pastLinkHold, unlisted)");
  });

  it("counts the cache's files only once the check listed them", () => {
    const packagesOnly = render({
      initialMode: "noBackup",
      initialChecks: {
        noBackup: check("noBackup", {
          ready: { files: 10, folders: 1, bytes: 2048, items: 10 },
          unlisted: [
            folder("node_modules", { included: true, files: 10, bytes: 2048, eligibleFiles: 10, foundBytes: 2048, inspected: true }),
            folder(".cache", { keptWhole: "sharedCache" })
          ]
        })
      }
    });
    expect(packagesOnly).toContain("Code Hangar found 10 files (2.0 KB) inside and checked each one.");
    expect(packagesOnly).toContain(".cache is a shared cache used by other programs, so it stays as one item and nothing in it is deleted.");
    const withCaches = render({
      initialMode: "noBackup",
      initialChecks: {
        noBackup: check("noBackup", {
          ready: { files: 12, folders: 1, bytes: 2078, items: 12 },
          unlisted: [
            folder("node_modules", { included: true, files: 10, bytes: 2048, eligibleFiles: 10, foundBytes: 2048, inspected: true }),
            folder(".cache", { included: true, files: 2, bytes: 30, eligibleFiles: 2, foundBytes: 30, inspected: true })
          ]
        })
      }
    });
    // The cache's two files join the count with the tick, and nothing stays.
    expect(withCaches).toContain("Code Hangar found 12 files (2.0 KB) inside and checked each one.");
    expect(withCaches).not.toContain("is a shared cache used by other programs");
    expect(withCaches).toContain("12 files in 1 folder · 2.0 KB · C:\\Projects\\Payments API");
    expect(withCaches).toContain("Delete 12 files permanently");
  });
});

describe("Delete dialog: slots and boundaries", () => {
  it("renders the optional slot only when given, and never names an AI entry itself", () => {
    const without = render({ initialChecks: { backupThenDelete: check("backupThenDelete") } });
    expect(without).not.toContain("delete-files-slot");
    const withSlot = render({ initialChecks: { backupThenDelete: check("backupThenDelete") }, secondOpinion: createElement("p", null, "advice-slot-marker") });
    expect(withSlot).toContain("advice-slot-marker");
    // The same buttons, ticks and modes with or without the slot.
    expect(radios(withSlot)).toEqual(radios(without));
    expect(dialogSource).not.toMatch(/Second opinion|Jev|decision_provider|DecisionProvider/);
  });

  it("can't be closed while a backup or a delete runs", () => {
    expect(dialogSource).toContain("if (runningRef.current) return false;\n    onClose(null);\n    return true;");
    expect(dialogSource).toContain("onMouseDown={() => { if (!running) onClose(null); }}");
    expect(dialogSource).toContain("{!running ? (\n            <button className=\"icon-button\"");
  });

  it("keeps its backup to itself and leaves the flow to reviewDeleteFlow", () => {
    expect(dialogSource).not.toMatch(/setMutationBackupId|setLastMutationMove|api\./);
    expect(dialogSource).toContain("from \"../reviewDeleteFlow\"");
  });

  it("is loaded only when opened", () => {
    expect(appSource).not.toMatch(/import\s*\{[^}]*DeleteFilesDialog[^}]*\}\s*from/);
    const mention = appSource.indexOf("views/DeleteFilesDialog");
    if (mention >= 0) expect(appSource.slice(Math.max(0, mention - 40), mention)).toContain("import(");
  });

  it("styles only inside the app shell", () => {
    const selectors = cssSource.replace(/\/\*[\s\S]*?\*\//g, "").match(/^[^{}@\n][^{}]*\{/gm) ?? [];
    expect(selectors.length).toBeGreaterThan(5);
    for (const selector of selectors) {
      for (const part of selector.replace("{", "").split(",")) expect(part.trim(), part).toMatch(/^\.app-shell /);
    }
  });
});

describe("Delete dialog: private and protected files can be cleaned too", () => {
  it("shows their own ticks, off by default, with what they hold", () => {
    // Product contract: a project can be cleaned completely. A check that keeps private
    // or protected files offers each kind its own tick and warning.
    expect(dialogSource).toContain("checked={Boolean(unlisted.private)}");
    expect(dialogSource).toContain("checked={Boolean(unlisted.protected)}");
    expect(NO_UNLISTED.private).toBe(false);
    expect(NO_UNLISTED.protected).toBe(false);
    expect(privateWarning(2, [".env", "id_rsa"])).toContain("2 private files stay (.env, id_rsa): they hold passwords, keys or other credentials.");
    expect(privateWarning(1, [])).toContain("the backup holds a copy of them, so keep it somewhere safe. .ssh folders always stay.");
    expect(protectedWarning(1, ["config.toml"])).toContain("1 protected file stays (config.toml)");
  });
});
