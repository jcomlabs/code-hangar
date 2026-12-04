// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { stayingLinksLine, stayingLinksNotListed } from "../deleteLinks";
import { keptCountPhrase, keptLine, keptReasonLabel, type ReviewDeleteDeps } from "../reviewDeleteFlow";
import type { BackupDeleteFacts, BackupDeleteSummary, DeleteCheck, MutationActivityBackup, OperationPlan } from "../types";
import { DeleteBackupDialog, backupDeleteFactsChanged, backupDeleteResultLine, backupFactsLine, backupForgottenLine, onlyCopySentence, unverifiableCopiesSentence } from "../views/DeleteBackupDialog";
import { DeleteFilesDialog } from "../views/DeleteFilesDialog";
import { backupDeleteStateLabel } from "../views/RecoveryView";

const read = (relative: string) => readFileSync(new URL(relative, import.meta.url), "utf8") as string;

const plan = { planId: "preview-17-1", target: { nodeId: 17, kind: "project", displayName: "Payments API", path: "C:\\Projects\\Payments API" } } as unknown as OperationPlan;
const never = () => new Promise<never>(() => undefined);
const deps: ReviewDeleteDeps = {
  check: never, confirm: never, start: never, pickFolder: never, backupFolderCheck: never, issueBackupToken: never, backupStart: never
};

function checkWithLinks(extra: Partial<DeleteCheck> = {}): DeleteCheck {
  return {
    previewId: "preview-noBackup",
    digest: `v2:${"a".repeat(64)}`,
    mode: "noBackup",
    expiresAt: "2099-01-01T00:00:00Z",
    needsBackup: false,
    ready: { files: 40, folders: 3, bytes: 4096, items: 40 },
    kept: [{ reason: "link", count: 2, examples: ["left-pad", "left-pad"] }],
    drives: [{ drive: "C:", freedBytes: 4096, recycleBin: { state: "notOffered" } }],
    folderWouldEmpty: false,
    backup: null,
    blocker: null,
    stayingLinks: [
      { path: "node_modules\\.pnpm\\node_modules\\left-pad", kind: "link" },
      { path: "node_modules\\left-pad", kind: "link" }
    ],
    stayingLinksTotal: 2,
    ...extra
  };
}

describe("Delete: links stay, everything else goes", () => {
  it("names links, cloud-synced files and files reached through a link", () => {
    expect(keptReasonLabel("link")).toBe("a link, never followed or deleted");
    expect(keptReasonLabel("cloudOnly")).toBe("synced by a cloud service such as OneDrive");
    expect(keptReasonLabel("insideLink")).toBe("reached through a link");
    expect(keptCountPhrase("link", 12)).toBe("12 links");
    expect(keptLine([{ reason: "link", count: 12, examples: [] }, { reason: "private", count: 1, examples: [] }]))
      .toBe("13 items stay where they are: 12 links, 1 private file.");
  });

  it("says how many links stay and lists every one by path", () => {
    const check = checkWithLinks();
    expect(stayingLinksLine(check)).toBe(
      "2 links stay where they are. Code Hangar never follows or deletes a link."
    );
    expect(stayingLinksNotListed(check)).toBe(0);
    const html = renderToStaticMarkup(createElement(DeleteFilesDialog, {
      plan,
      target: { name: "Payments API", kind: "project", path: "C:\\Projects\\Payments API" },
      deps,
      progress: null,
      onStop: () => undefined,
      onClose: () => undefined,
      onFinished: () => undefined,
      initialMode: "noBackup",
      initialChecks: { noBackup: check }
    }));
    expect(html).toContain("2 links stay where they are.");
    expect(html).toContain('aria-label="Links that stay"');
    expect(html).toContain("<code>node_modules\\.pnpm\\node_modules\\left-pad</code>");
    expect(html).toContain("<code>node_modules\\left-pad</code>");
    // The list isn't refused: the delete button counts only the files that go.
    expect(html).toContain("Delete 40 files permanently");
  });

  it("mixes kinds, and counts what the list couldn't hold", () => {
    expect(stayingLinksLine({
      stayingLinks: [
        { path: "docs\\synced.md", kind: "cloudOnly" },
        { path: "vendor\\lib", kind: "link" },
        { path: "vendor\\lib\\x.js", kind: "insideLink" }
      ],
      stayingLinksTotal: 3
    })).toBe("1 link, 1 file synced by a cloud service, 1 reached through a link stay where they are. Code Hangar never follows or deletes a link.");
    const capped = { stayingLinks: [{ path: "a", kind: "link" as const }], stayingLinksTotal: 10_001 };
    expect(stayingLinksLine(capped)).toContain("10,001 links, synced items and files a link points to stay where they are.");
    expect(stayingLinksNotListed(capped)).toBe(10_000);
    expect(stayingLinksLine({ stayingLinks: [], stayingLinksTotal: 0 })).toBeNull();
    expect(stayingLinksLine({})).toBeNull();
  });
});

// Review round 2, L1 + L4: files a link points to stay, are counted and listed;
// the line never claims "everything else is deleted" while other groups stay.
describe("Delete: what a link points to stays", () => {
  it("says how many files stay because a link points to them, from the full counts", () => {
    const check = checkWithLinks({
      ready: { files: 1, folders: 0, bytes: 10, items: 1 },
      kept: [
        { reason: "link", count: 2, examples: [] },
        { reason: "linkTarget", count: 30, examples: [] },
        { reason: "private", count: 1, examples: [] }
      ],
      stayingLinks: [
        { path: "node_modules\\.pnpm\\left-pad@1.3.0\\node_modules\\left-pad\\index.js", kind: "linkTarget" },
        { path: "node_modules\\left-pad", kind: "link" }
      ],
      stayingLinksTotal: 32
    });
    const line = stayingLinksLine(check);
    expect(line).toBe("2 links stay where they are. Code Hangar never follows or deletes a link. 30 files stay because a link points to them.");
    expect(line).not.toContain("Everything else is deleted");
    expect(stayingLinksLine({ ...check, kept: [{ reason: "link", count: 1, examples: [] }, { reason: "linkTarget", count: 1, examples: [] }] }))
      .toBe("1 link stays where it is. Code Hangar never follows or deletes a link. 1 file stays because a link points to it.");
    expect(keptReasonLabel("linkTarget")).toBe("a link points here");
    expect(keptCountPhrase("linkTarget", 3)).toBe("3 files a link points to");
    const html = renderToStaticMarkup(createElement(DeleteFilesDialog, {
      plan,
      target: { name: "Payments API", kind: "project", path: "C:\\Projects\\Payments API" },
      deps,
      progress: null,
      onStop: () => undefined,
      onClose: () => undefined,
      onFinished: () => undefined,
      initialMode: "noBackup",
      initialChecks: { noBackup: check }
    }));
    expect(html).toContain("30 files stay because a link points to them.");
    expect(html).toContain("<code>node_modules\\.pnpm\\left-pad@1.3.0\\node_modules\\left-pad\\index.js</code>");
    expect(html).toContain("a link points here");
  });

  it("reports a link Code Hangar couldn't read and the files kept next to it", () => {
    const line = stayingLinksLine({
      stayingLinks: [
        { path: "pkg\\broken", kind: "unreadLink" },
        { path: "pkg\\a.txt", kind: "besideUnreadLink" },
        { path: "pkg\\b.txt", kind: "besideUnreadLink" }
      ],
      stayingLinksTotal: 3
    });
    expect(line).toBe("1 link stays where it is. Code Hangar never follows or deletes a link. Code Hangar couldn't read where 1 link points, so the other 2 files in this list stay too.");
    expect(keptReasonLabel("unreadLink")).toBe("a link Code Hangar couldn't read");
    expect(keptReasonLabel("besideUnreadLink")).toBe("a link Code Hangar couldn't read may point here");
    // A delete never takes Code Hangar's own copies (hangar-mutation KeptReason::CodeHangarCopy).
    expect(keptReasonLabel("codeHangarCopy")).toBe("a Code Hangar backup or recovery copy");
    expect(keptCountPhrase("codeHangarCopy", 3)).toBe("3 in a backup or recovery folder Code Hangar keeps");
  });
});

const backup: MutationActivityBackup = {
  id: 7,
  level: "standard",
  destination: "D:\\Backups\\Payments API",
  manifestPath: "D:\\Backups\\Payments API\\codehangar-backup-manifest.json",
  totalBytes: 2_254_857_830,
  verified: true,
  createdAt: "2026-09-25T10:00:00Z"
};

function facts(extra: Partial<BackupDeleteFacts> = {}): BackupDeleteFacts {
  return {
    backupId: 7,
    folder: "D:\\Backups\\Payments API",
    bytes: 2_254_857_830,
    files: 1240,
    onlyCopyFiles: 0,
    onlyCopy: [],
    unfinished: false,
    alreadyGone: false,
    blocker: null,
    digest: "bd2:x",
    ...extra
  };
}

function renderBackupDialog(initialFacts: BackupDeleteFacts) {
  return renderToStaticMarkup(createElement(DeleteBackupDialog, {
    backup,
    initialFacts,
    onClose: () => undefined,
    onDeleted: () => undefined
  }));
}

describe("Recovery › Delete backup…", () => {
  it("offers Forget this backup only when its list of files is gone (CV-5)", () => {
    const gone = facts({
      canForget: true,
      blocker: { code: "listUnreadable", message: "This backup's list of files is missing or can't be read." }
    });
    const html = renderBackupDialog(gone);
    expect(html).toContain("Forget this backup…");
    expect(html).toContain("Deletes nothing. Windows asks you first.");
    // The consequence of forgetting is visible, not only in the hover help.
    expect(html).toContain("so a later cleanup could delete them. Nothing is deleted now.");
    expect(/<button[^>]*>Delete backup<\/button>/.exec(html)?.[0]).toContain("disabled");
    expect(renderBackupDialog(facts())).not.toContain("Forget this backup");
    expect(renderBackupDialog(facts({ blocker: { code: "heldFiles", message: "Files in a recovery folder still need it." } })))
      .not.toContain("Forget this backup");
    expect(backupForgottenLine("D:\\Backups\\Payments API")).toBe(
      "Code Hangar no longer protects the files in D:\\Backups\\Payments API. Nothing was deleted."
    );
  });

  it("asks for the tick before forgetting the only copy of deleted files (DV-2)", () => {
    const html = renderBackupDialog(facts({
      canForget: true,
      files: 0,
      onlyCopyFiles: 3,
      onlyCopy: [{ folder: "C:\\Projects\\Payments API", name: "Payments API", files: 3 }],
      blocker: { code: "listUnreadable", message: "This backup's list of files is gone." }
    }));
    expect(html).toContain("Code Hangar&#x27;s records say this backup is the only copy of 3 files you deleted from Payments API.");
    expect(html).toContain("I understand Code Hangar can&#x27;t put these 3 files back after I forget this backup");
    const forget = /<button[^>]*>Forget this backup…<\/button>/.exec(html)?.[0] ?? "";
    expect(forget).toContain("disabled");
    expect(forget).toContain("Tick the box first.");
    expect(read("../views/DeleteBackupDialog.tsx")).toContain(
      "api.mutationDeleteBackupForget(facts.backupId, facts.digest, forgetNeedsTick && acknowledged ? onlyCopyFiles : 0)"
    );
    // With no only copy, Forget needs no tick.
    const plain = renderBackupDialog(facts({ canForget: true, blocker: { code: "listUnreadable", message: "gone" } }));
    expect(/<button[^>]*>Forget this backup…<\/button>/.exec(plain)?.[0]).not.toContain("disabled");
  });

  it("states size and folder, and needs no tick when nothing depends on it", () => {
    const html = renderBackupDialog(facts());
    expect(html).toContain("Delete this backup?");
    expect(html).toContain("1,240 files · 2.1 GB in D:\\Backups\\Payments API.");
    expect(html).toContain("No file you deleted has this backup as its only copy.");
    expect(html).toContain("Anything else in the folder stays");
    // Not the only copy, and still it says in plain sight that it can't be undone.
    expect(html).toContain("This permanently deletes these backup copies. Code Hangar can&#x27;t get them back.");
    expect(renderBackupDialog(facts())).not.toContain("so a later cleanup could delete them");
    expect(html).not.toContain('type="checkbox"');
    const button = /<button[^>]*>Delete backup<\/button>/.exec(html)?.[0] ?? "";
    expect(button).not.toContain("disabled");
  });

  it("warns when it is the only copy of deleted files and keeps Delete off until the tick", () => {
    const only = facts({ onlyCopyFiles: 12, onlyCopy: [{ folder: "C:\\Projects\\Payments API", name: "Payments API", files: 12 }] });
    expect(onlyCopySentence(only.onlyCopy[0])).toBe(
      "This backup is the only copy of 12 files you deleted from Payments API. After this they can't be recovered."
    );
    expect(onlyCopySentence({ name: "notes", files: 1 })).toBe(
      "This backup is the only copy of 1 file you deleted from notes. After this it can't be recovered."
    );
    const html = renderBackupDialog(only);
    expect(html).toContain("This backup is the only copy of 12 files you deleted from Payments API. After this they can&#x27;t be recovered.");
    expect(html).toContain("<code>C:\\Projects\\Payments API</code>");
    expect(html).toContain("I understand these 12 files can&#x27;t be recovered after this");
    const button = /<button[^>]*>Delete backup<\/button>/.exec(html)?.[0] ?? "";
    expect(button).toContain("disabled");
  });

  it("shows each affected folder before the acknowledgement", () => {
    const html = renderBackupDialog(facts({
      onlyCopyFiles: 2,
      onlyCopy: [
        { folder: "C:\\Projects\\Payments API", name: "Payments API", files: 1 },
        { folder: "C:\\Archive\\Payments API", name: "Payments API", files: 1 }
      ]
    }));
    expect(html).toContain("<code>C:\\Projects\\Payments API</code>");
    expect(html).toContain("<code>C:\\Archive\\Payments API</code>");
    expect(html).toContain("I understand these 2 files can&#x27;t be recovered after this");
    expect(/<button[^>]*>Delete backup<\/button>/.exec(html)?.[0]).toContain("disabled");
  });

  it("separates confirmed and uncertain versions from the same folder before enabling deletion", () => {
    const group = { folder: "C:\\Example", name: "Example", files: 3, unverifiedDeletedVersions: 2 };
    const html = renderBackupDialog(facts({ onlyCopyFiles: 3, unverifiedDeletedVersions: 2, onlyCopy: [group] }));
    expect(html).toContain("This backup is the only copy of 1 file you deleted from Example.");
    expect(html).toContain("For 2 files in the same folder, older records give the path but do not identify the deleted version.");
    expect(html).toContain("I understand that deleting this backup can permanently remove the last copies of these files.");
    expect(html).not.toContain("the only copy of 3 files");
    expect(onlyCopySentence({ ...group, files: 2 })).not.toContain("is the only copy");
    expect(html).toContain('type="checkbox"');
    expect(/<button[^>]*>Delete backup<\/button>/.exec(html)?.[0]).toContain("disabled");
  });

  // The check proves other backups' copies in full; an older backup's copy can't be verified.
  it("says an older backup's copy can't be verified, so it doesn't count", () => {
    const html = renderBackupDialog(facts({
      onlyCopyFiles: 3, unverifiableOtherCopies: 2,
      onlyCopy: [{ folder: "C:\\Projects\\Payments API", name: "Payments API", files: 3 }]
    }));
    expect(html).toContain("Another backup also has 2 of these files, but an older version of Code Hangar made it and didn&#x27;t record enough to check its copy. It can&#x27;t be verified, so it doesn&#x27;t count.");
    expect(unverifiableCopiesSentence(1)).toContain("Another backup also has 1 of these files");
    expect(renderBackupDialog(facts({ onlyCopyFiles: 1, onlyCopy: [{ folder: "C:\\x", name: "x", files: 1 }] }))).not.toContain("older version");
  });

  // The check reads other copies in full. If anything changes before delete,
  // the previous groups and acknowledgement cannot be reused.
  it("reloads changed facts and clears the old acknowledgement", () => {
    const changed = "Recovery changed since you opened this, so nothing was deleted. Review the updated facts and confirm again.";
    expect(backupDeleteFactsChanged(changed)).toBe(true);
    expect(backupDeleteFactsChanged(new Error(changed))).toBe(true);
    expect(backupDeleteFactsChanged("Tick the box to confirm you understand those files can't be recovered after this. Nothing was deleted.")).toBe(false);
    const dialog = read("../views/DeleteBackupDialog.tsx");
    expect(dialog).toContain("setAcknowledged(false)");
    expect(dialog).toContain("setFacts(null)");
    expect(dialog).toContain("api.mutationDeleteBackupCheck(backup.id)");
    expect(dialog).not.toContain("foundOnlyCopy");
    expect(dialog).toContain("mutationDeleteBackupStart(facts.backupId, facts.digest, acknowledged ? onlyCopyFiles : 0, permission.token)");
    expect(read("../api.ts")).toContain('"mutation_delete_backup_start", { backupId, digest, acknowledgedOnlyCopyFiles, token }');
  });

  it("offers a read-only check again when refreshing changed facts fails", () => {
    const dialog = read("../views/DeleteBackupDialog.tsx");
    const retry = dialog.slice(dialog.indexOf("const checkAgain = async"), dialog.indexOf("const runDelete = async"));
    expect(retry).toContain("api.mutationDeleteBackupCheck(backup.id)");
    expect(retry).toContain("setAcknowledged(false)");
    expect(retry).toContain("setError(backendErrorParagraph(checkError");
    expect(retry).toContain("setCheckingAgain(false)");
    expect(dialog).toContain("if (await checkAgain())");
    expect(dialog).toContain("!facts && !running && !checkingAgain");
    expect(dialog).toContain("onClick={() => void checkAgain()}>Check again</button>");
    expect(dialog).toContain("aria-busy={running || checkingAgain || (!facts && !error)}");
  });

  // Review round 2, L3: a moved or renamed backup folder isn't "already gone".
  it("says it can't find a moved folder and still asks for the tick", () => {
    const moved = facts({
      files: 0, bytes: 0, alreadyGone: true, folderMissing: true,
      onlyCopyFiles: 2, onlyCopy: [{ folder: "C:\\Projects\\Payments API", name: "Payments API", files: 2 }]
    });
    expect(backupFactsLine(moved)).toBe(
      "Code Hangar can't find this folder: D:\\Backups\\Payments API. If you moved or renamed it, its copies are still there and Code Hangar won't look for them. Deleting removes this backup from Recovery."
    );
    const html = renderBackupDialog(moved);
    expect(html).toContain("Code Hangar can&#x27;t find this folder");
    expect(html).not.toContain("already gone");
    expect(html).toContain("Code Hangar&#x27;s records say this backup is the only copy of 2 files you deleted from Payments API.");
    expect(/<button[^>]*>Delete backup<\/button>/.exec(html)?.[0]).toContain("disabled");
  });

  // Review round 2, L5: the retry after an interrupted delete names what it finishes.
  it("says a retry removes the empty folders an interrupted delete left", () => {
    expect(backupFactsLine(facts({ alreadyGone: true, unfinished: true }))).toContain("removes the empty folders it left");
    expect(backupFactsLine(facts({ alreadyGone: true }))).toBe("Its folder and list of files are already gone. Deleting removes it from Recovery.");
  });

  it("explains why it can't be deleted while recovery files need it", () => {
    const html = renderBackupDialog(facts({
      blocker: { code: "heldFiles", message: "3 files you moved to a recovery folder are still waiting in Recovery, and Code Hangar checks this backup before it restores them or deletes them permanently. Restore or delete those files first, then delete this backup. Nothing was deleted." }
    }));
    expect(html).toContain("Restore or delete those files first");
    expect(/<button[^>]*>Delete backup<\/button>/.exec(html)?.[0]).toContain("disabled");
  });

  it("reports the result in plain words", () => {
    const done: BackupDeleteSummary = {
      operationId: 1, backupId: 7, folder: "D:\\Backups\\Payments API", deletedFiles: 1240, deletedBytes: 2_254_857_830,
      alreadyGoneFiles: 0, kept: [], complete: true, folderRemoved: true
    };
    expect(backupDeleteResultLine(done)).toBe("Deleted the backup in D:\\Backups\\Payments API: 1,240 files and freed 2.1 GB. Your project files weren't touched.");
    expect(backupDeleteResultLine({ ...done, folderRemoved: false })).toContain("The folder stays because it holds other files.");
    expect(backupDeleteResultLine({ ...done, complete: false, deletedFiles: 1239, kept: [{ path: "x", reason: "it's open in another program" }] }))
      .toBe("Deleted 1,239 files from the backup in D:\\Backups\\Payments API. 1 file stayed, so the backup stays in Recovery. Your project files weren't touched.");
    expect(backupDeleteStateLabel({ deleteState: "deleting" })).toContain("Delete didn't finish");
    expect(backupDeleteStateLabel({ deleteState: null })).toBeNull();
  });

  it("is loaded on demand and reaches only the person-only commands", () => {
    const recovery = read("../views/RecoveryView.tsx");
    expect(recovery).toContain('lazy(() => import("./DeleteBackupDialog")');
    expect(recovery).not.toMatch(/^import[^\n]*from "\.\/DeleteBackupDialog"/m);
    expect(recovery).toContain("Delete backup…");
    const api = read("../api.ts");
    expect(api).toContain('"mutation_delete_backup_check"');
    expect(api).toContain('"mutation_delete_backup_start"');
  });
});

describe("Recycle Bin sends in the last-copy warning", () => {
  // 24 Nov: a file sent to the Recycle Bin and later emptied left a backup as its last copy,
  // with no warning. They now count, worded for what Code Hangar can't see.
  it("says the backup is the last copy if the bin was emptied", () => {
    expect(onlyCopySentence({ name: "notes", files: 1, recycledFiles: 1 })).toBe(
      "You sent 1 file from notes to the Recycle Bin. If you have emptied it since, this backup holds the last copy."
    );
    expect(onlyCopySentence({ name: "notes", files: 3, recycledFiles: 1 })).toBe(
      "This backup is the only copy of 2 files you deleted from notes. After this they can't be recovered. You sent 1 file from notes to the Recycle Bin. If you have emptied it since, this backup holds the last copy."
    );
  });
});