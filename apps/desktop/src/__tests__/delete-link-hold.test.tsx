// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import { heldLinkWhere, linkHoldPassedLine, linkHoldExplanation } from "../deleteLinks";
import type { ReviewDeleteDeps } from "../reviewDeleteFlow";
import { backUpForDelete, keptLinks, reviewDeleteDepsFromApi, type ReviewDeleteApi } from "../reviewDeleteFlow";
import { reviewDeleteOperationTitle } from "../views/RecoveryView";
import type { DeleteCheck, DeleteLinkHold, DeleteLinkHoldPlace, OperationPlan, ReviewDeleteMode } from "../types";
import { DeleteFilesDialog } from "../views/DeleteFilesDialog";
import LinkHoldSecondOpinion, { LINK_HOLD_SECOND_OPINION_COPY, linkHoldSecondOpinionCopy } from "../views/LinkHoldSecondOpinion";

vi.mock("../views/SecondOpinionSlot", () => ({ default: () => createElement("p", null, "second-opinion-slot-stub") }));

// Review & clean › Delete when a link points back to the folder being cleaned, or to a folder
// that holds it : every file stays, the dialog explains why in
// plain words (both editions). Only the AI Connector offers an advisory second opinion and a
// separate local approval to check the exact list past the link. The backend enforces the pass
// independently of the model's answer (delete_flow.rs).

const dialogSource = readFileSync(new URL("../views/DeleteFilesDialog.tsx", import.meta.url), "utf8") as string;
const askSource = readFileSync(new URL("../views/LinkHoldSecondOpinion.tsx", import.meta.url), "utf8") as string;
const deleteLinksSource = readFileSync(new URL("../deleteLinks.ts", import.meta.url), "utf8") as string;

// The Local edition carries no trace of the app's own AI (base-ai-cleanliness.test.ts).
const OWN_AI = ["AI", "Second opinion", "second opinion", "Jev", "General AI"];
function assertNoAi(label: string, text: string) {
  for (const word of OWN_AI) expect(new RegExp(`\\b${word}\\b`).test(text), `${label} names "${word}": ${text}`).toBe(false);
}

const plan = { planId: "preview-17-1", target: { nodeId: 17, kind: "directory", displayName: "node_modules", path: "C:\\app\\node_modules" } } as unknown as OperationPlan;
const never = () => new Promise<never>(() => undefined);
const deps: ReviewDeleteDeps = {
  check: never, confirm: never, start: never, pickFolder: never, backupFolderCheck: never, issueBackupToken: never, backupStart: never
};

function hold(extra: Partial<DeleteLinkHold> = {}): DeleteLinkHold {
  return {
    links: [{ path: "node_modules\\.bin\\app", target: "C:\\app", levelsAbove: 1 }],
    linksTotal: 1,
    unread: 0,
    passable: true,
    passed: false,
    ...extra
  };
}

function check(mode: ReviewDeleteMode, extra: Partial<DeleteCheck> = {}): DeleteCheck {
  return {
    previewId: null,
    digest: null,
    mode,
    expiresAt: null,
    needsBackup: mode === "backupThenDelete",
    ready: { files: 0, folders: 0, bytes: 0, items: 0 },
    kept: [{ reason: "linkTarget", count: 40, examples: ["index.js"] }, { reason: "link", count: 1, examples: ["app"] }],
    drives: [{ drive: "C:", freedBytes: 0, recycleBin: { state: "fits" } }],
    folderWouldEmpty: false,
    backup: null,
    blocker: null,
    stayingLinks: [{ path: "node_modules\\.bin\\app", kind: "link" }],
    stayingLinksTotal: 41,
    linkHold: hold(),
    ...extra
  };
}

function render(props: Partial<Parameters<typeof DeleteFilesDialog>[0]> = {}) {
  return renderToStaticMarkup(createElement(DeleteFilesDialog, {
    plan,
    target: { name: "node_modules", kind: "folder", path: "C:\\app\\node_modules" },
    deps,
    progress: null,
    onStop: () => undefined,
    onClose: () => undefined,
    onFinished: () => undefined,
    ...props
  }));
}

describe("the plain explanation (both editions)", () => {
  it("says what the link is, where it points and why nothing is deleted", () => {
    const text = linkHoldExplanation(hold());
    expect(text?.title).toBe("Nothing here will be deleted: a link points to a folder that holds this one.");
    expect(text?.body).toBe("A link (a junction or symbolic link) shows a folder's files in a second place. Deleting the files here would also empty what the link shows. Code Hangar never follows or deletes a link, so it keeps every file in this list.");
    expect(linkHoldExplanation(hold({ links: [{ path: "self", target: "C:\\app\\node_modules", levelsAbove: 0 }] }))?.title)
      .toBe("Nothing here will be deleted: a link points back to this folder.");
    expect(linkHoldExplanation(hold({ linksTotal: 3 }))?.title)
      .toBe("Nothing here will be deleted: 3 links point back to this folder or a folder that holds it.");
    expect(heldLinkWhere({ path: "x", target: "C:\\app", levelsAbove: 2 })).toBe("points to C:\\app, which holds this folder");
    expect(heldLinkWhere({ path: "x", target: "C:\\app\\node_modules", levelsAbove: 0 })).toBe("points to this folder itself");
    // Nothing to explain without a hold, or once it was passed.
    expect(linkHoldExplanation(null)).toBeNull();
    expect(linkHoldExplanation(hold({ passed: true }))).toBeNull();
  });

  it("never sends the person to delete the link by hand, and names no AI", () => {
    const text = linkHoldExplanation(hold());
    for (const line of [text?.title ?? "", text?.body ?? "", linkHoldPassedLine(1), linkHoldPassedLine(3), heldLinkWhere(hold().links[0])]) {
      assertNoAi("explanation", line);
      expect(line).not.toMatch(/by hand|yourself|delete the link|remove the link/i);
    }
    // deleteLinks.ts ships in both editions.
    const code = deleteLinksSource.replace(/\/\/[^\n]*|\/\*[\s\S]*?\*\//g, "");
    assertNoAi("deleteLinks.ts", code);
  });

  it("shows the explanation and each link in the dialog, with no AI and no way past it without a slot", () => {
    const html = render({ initialChecks: { backupThenDelete: check("backupThenDelete") } });
    expect(html).toContain("Nothing here will be deleted: a link points to a folder that holds this one.");
    expect(html).toContain("<code>node_modules\\.bin\\app</code> points to C:\\app, which holds this folder");
    expect(html).not.toContain("delete-files-slot");
    expect(html).not.toContain(LINK_HOLD_SECOND_OPINION_COPY.checkAgain);
    assertNoAi("dialog without a slot", html.replace(/<[^>]+>/g, " "));
    // The dialog itself never names an AI entry (the slot is the host's).
    expect(dialogSource).not.toMatch(/Second opinion|Jev|decision_provider|DecisionProvider/);
  });

  it("says the link stays once a check passed the hold, and explains nothing else", () => {
    const passed = check("noBackup", {
      previewId: "p", digest: `v2:${"a".repeat(64)}`, expiresAt: "2099-01-01T00:00:00Z",
      ready: { files: 40, folders: 3, bytes: 4096, items: 40 },
      kept: [{ reason: "link", count: 1, examples: ["app"] }],
      stayingLinksTotal: 1,
      linkHold: hold({ passed: true })
    });
    const html = render({ initialMode: "noBackup", initialChecks: { noBackup: passed } });
    expect(html).toContain("The link stays where it is and isn&#x27;t followed.");
    expect(html).not.toContain("Nothing here will be deleted");
    // The usual confirmation still applies: the tick, then the exact count.
    expect(html).toContain("I understand these files can&#x27;t be recovered");
    expect(/<button[^>]*>Delete 40 files permanently<\/button>/.exec(html)?.[0]).toContain("disabled");
  });

  it("says the links stay, in the plural, when more than one link passed the hold", () => {
    // Two or three links hold this list; the sentence under the button the person just pressed
    // must not talk about a single link.
    const passed = check("noBackup", {
      previewId: "p", digest: `v2:${"a".repeat(64)}`, expiresAt: "2099-01-01T00:00:00Z",
      ready: { files: 40, folders: 3, bytes: 4096, items: 40 },
      kept: [{ reason: "link", count: 2, examples: ["app", "app2"] }],
      stayingLinksTotal: 2,
      linkHold: hold({
        passed: true,
        linksTotal: 2,
        links: [
          { path: "node_modules\\.bin\\app", target: "C:\\app", levelsAbove: 1 },
          { path: "node_modules\\.bin\\app2", target: "C:\\app2", levelsAbove: 1 }
        ]
      })
    });
    const html = render({ initialMode: "noBackup", initialChecks: { noBackup: passed } });
    expect(html).toContain("The links stay where they are and aren&#x27;t followed.");
    expect(html).toContain("What they point to outside this list isn&#x27;t touched.");
    expect(html).not.toContain("The link stays where it is");
    expect(linkHoldPassedLine(2)).toBe(linkHoldPassedLine(7));
    expect(linkHoldPassedLine(1)).not.toBe(linkHoldPassedLine(2));
  });
});

describe("the slot gets the hold and a way to check again past it", () => {
  it("passes the check's hold to the host's slot for the way picked now", () => {
    const seen: Array<{ mode: ReviewDeleteMode; place: DeleteLinkHoldPlace }> = [];
    render({
      initialChecks: { backupThenDelete: check("backupThenDelete") },
      secondOpinion: (mode, place) => { seen.push({ mode, place }); return createElement("p", null, "slot"); }
    });
    expect(seen.at(-1)?.mode).toBe("backupThenDelete");
    expect(seen.at(-1)?.place.linkHold).toEqual(hold());
    expect(typeof seen.at(-1)?.place.deletePastLink).toBe("function");
  });

  it("checks again past the hold only when asked, and falls back when the backend refuses", () => {
    const pastLink = dialogSource.slice(dialogSource.indexOf("const deletePastLink"), dialogSource.indexOf("const slotContent"));
    expect(pastLink).toContain("pendingLinkHoldApproval.current = { capability, context: capabilityContext, uiGeneration }");
    expect(pastLink).toContain("shownLinkHoldApproval.current !== capabilityCallback");
    expect(pastLink).toContain("shownLinkHoldApproval.current = null");
    expect(pastLink).toContain("setPastLinkHold(true)");
    expect(pastLink).toContain("checksWithout(current, mode)");
    expect(pastLink).toContain("setAcknowledged(false)");
    const runCheck = dialogSource.slice(dialogSource.indexOf("const runCheck"), dialogSource.indexOf("// Each mode reviews its own list"));
    expect(runCheck).toContain("const pending = pendingLinkHoldApproval.current");
    expect(runCheck).toContain("pendingLinkHoldApproval.current = null");
    expect(runCheck.indexOf("pendingLinkHoldApproval.current = null")).toBeLessThan(runCheck.indexOf("await deps.check"));
    expect(runCheck).toContain("pending.context === context");
    expect(runCheck).toContain("await deps.check(plan, forMode, backupId, pastLinkHold, undefined, localApproval)");
    expect(runCheck).toContain("pastLinkHold ? await deps.check(plan, forMode, backupId, true) : await deps.check(plan, forMode, backupId)");
    expect(runCheck).toContain('check.blocker?.code.startsWith("linkHold")');
    expect(runCheck).toContain("setPastLinkHold(false)");
    // The five-minute and post-backup rechecks can reuse an approval but cannot mint or renew one.
    const recheck = dialogSource.slice(dialogSource.indexOf("const recheck"), dialogSource.indexOf("// After 5 minutes"));
    expect(recheck).toContain('runCheck(previous.mode, backupId, "keep")');
    expect(recheck).toContain("invalidateLinkHoldCapability()");
    expect(recheck).not.toContain("pendingLinkHoldApproval.current = {");
    // A new way to delete starts held again, and a backup made past the hold is checked past it.
    const pickMode = dialogSource.slice(dialogSource.indexOf("const pickMode"), dialogSource.indexOf("const runBackup"));
    expect(pickMode).toContain("setPastLinkHold(false)");
    expect(dialogSource).toContain("backUpForDelete(deps, plan, destination, allowSameVolume, pastLinkHold, unlisted)");
  });

  it("asks the backend past the hold only when told to", async () => {
    const calls: unknown[][] = [];
    const api = {
      mutationDeleteCheck: (...args: unknown[]) => { calls.push(args); return Promise.resolve(check("noBackup")); }
    } as unknown as ReviewDeleteApi;
    const wired = reviewDeleteDepsFromApi(api);
    await wired.check(plan, "noBackup", null);
    await wired.check(plan, "noBackup", null, true);
    const capability = { challenge: "a".repeat(64), generation: 7 };
    await wired.check(plan, "noBackup", null, true, undefined, capability);
    expect(calls).toEqual([[plan, "noBackup", null], [plan, "noBackup", null, true], [plan, "noBackup", null, true, undefined, capability]]);
    // Folders kept as one item go only when ticked , with or without the hold.
    const ticked = { rebuildable: true, git: false, caches: false };
    await wired.check(plan, "noBackup", null, false, { rebuildable: false, git: false, caches: false });
    await wired.check(plan, "noBackup", null, false, ticked);
    await wired.check(plan, "noBackup", null, true, ticked);
    await wired.check(plan, "noBackup", null, true, ticked, capability);
    expect(calls.slice(3)).toEqual([[plan, "noBackup", null], [plan, "noBackup", null, false, ticked], [plan, "noBackup", null, true, ticked], [plan, "noBackup", null, true, ticked, capability]]);
  });
});

describe("the AI Connector's ask about the link", () => {
  it("offers the person's local choice independently of any second-opinion answer", () => {
    const html = renderToStaticMarkup(createElement(LinkHoldSecondOpinion, {
      context: { kind: "reviewDeleteLinks", planJobId: "plan-3", mode: "noBackup" },
      linkHold: hold(),
      deletePastLink: () => undefined
    }));
    expect(html).toContain(LINK_HOLD_SECOND_OPINION_COPY.pointer);
    expect(html).toContain("second-opinion-slot-stub");
    expect(html.replace(/&#x27;/g, "'")).toContain(LINK_HOLD_SECOND_OPINION_COPY.localDecision);
    expect(html).toContain(LINK_HOLD_SECOND_OPINION_COPY.checkAgain);
    expect(html).toContain("type=\"checkbox\"");
  });

  it("offers nothing past a link it couldn't read", () => {
    const html = renderToStaticMarkup(createElement(LinkHoldSecondOpinion, {
      context: { kind: "reviewDeleteLinks", planJobId: "plan-3", mode: "noBackup" },
      linkHold: hold({ passable: false, unread: 1 }),
      deletePastLink: () => undefined
    }));
    expect(html.replace(/&#x27;/g, "'")).toContain(LINK_HOLD_SECOND_OPINION_COPY.unreadable);
    expect(html).not.toContain("second-opinion-slot-stub");
  });

  it("needs only the person's I understand tick, while every AI answer stays advisory", () => {
    expect(askSource).toContain('answer === "yes" ? <p role="status">{copy.yes}</p>');
    expect(askSource).toContain("disabled={!understood}");
    expect(askSource).toContain("onClick={() => { if (understood) deletePastLink(); }}");
    const onAnswer = askSource.slice(askSource.indexOf("const onAnswer"), askSource.indexOf("return <div"));
    expect(onAnswer).not.toContain("setUnderstood");
    expect(askSource.indexOf('answer === "yes"')).toBeGreaterThan(askSource.indexOf("const onAnswer"));
    // The answer is visible advice; it never unlocks, deletes or checks by itself.
    expect(askSource).not.toMatch(/invoke\(|mutation_delete|api\./);
    expect(LINK_HOLD_SECOND_OPINION_COPY.understand).toBe("I understand every file in this list will be deleted, except the link");
    expect(LINK_HOLD_SECOND_OPINION_COPY.checkAgainHelp).toContain("Windows question (No is selected by default)");
    expect(LINK_HOLD_SECOND_OPINION_COPY.checkAgainHelp).toContain("confirm the delete separately");
  });

  // Coordinator follow-up of 26 Sep 2026: "the link" only when exactly one link keeps the list.
  it("says the link for exactly one link and the links for more", () => {
    const one = linkHoldSecondOpinionCopy(1);
    expect(one).toEqual(LINK_HOLD_SECOND_OPINION_COPY);
    expect(one.understand).toBe("I understand every file in this list will be deleted, except the link");
    expect(one.checkAgain).toBe("Check the files, keeping only the link");
    const three = linkHoldSecondOpinionCopy(3);
    expect(three.pointer).toBe("Not sure what to do? You can ask for a second opinion about these links. Its answer is advice only and cannot pass the link hold.");
    expect(three.yes).toBe("The second opinion says Yes. That answer is advice only: it cannot pass the link hold or authorize deletion.");
    expect(three.localDecision).toBe("Review the warning and decide yourself. If you continue, Windows asks you to approve these exact link and list facts. After Yes, every file in this list can be deleted except the links. The links stay and aren't followed, and what they point to outside this list isn't touched.");
    expect(three.understand).toBe("I understand every file in this list will be deleted, except the links");
    expect(three.checkAgain).toBe("Check the files, keeping only the links");
    expect(three.checkAgainHelp).toBe("Asks you in a Windows question (No is selected by default). Only Yes checks this list again so every file except the links can be deleted. Nothing is deleted until you confirm the delete separately.");
    expect(three.group).toBe("Delete past the links");
    // ("the link hold" names the hold itself, one whatever the number of links.)
    for (const line of Object.values(three)) expect(line).not.toMatch(/\bthe link\b(?! hold)|\bthis link\b|\bit points\b/);
    const html = renderToStaticMarkup(createElement(LinkHoldSecondOpinion, {
      context: { kind: "reviewDeleteLinks", planJobId: "plan-3", mode: "noBackup" },
      linkHold: hold({
        links: [
          { path: "node_modules\\self", target: "C:\\app", levelsAbove: 1 },
          { path: "node_modules\\up", target: "C:\\", levelsAbove: 2 },
          { path: "node_modules\\.bin\\app", target: "C:\\app", levelsAbove: 1 }
        ],
        linksTotal: 3
      }),
      deletePastLink: () => undefined
    }));
    expect(html).toContain(three.pointer);
    expect(html).not.toContain(one.pointer);
    // Every string the local-decision step shows comes from the copy for every link that stays: the ones
    // holding the list and any other (a link pointing outside the project stays too).
    expect(askSource).toContain("const copy = linkHoldSecondOpinionCopy(Math.max(linkHold.linksTotal, linksKept));");
    const oneHoldingPlusOutward = renderToStaticMarkup(createElement(LinkHoldSecondOpinion, {
      context: { kind: "reviewDeleteLinks", planJobId: "plan-4", mode: "noBackup" },
      linkHold: hold({ links: [{ path: "node_modules\\self", target: "C:\\app", levelsAbove: 1 }], linksTotal: 1 }),
      deletePastLink: () => undefined,
      linksKept: 2
    }));
    expect(oneHoldingPlusOutward).toContain(linkHoldSecondOpinionCopy(2).pointer);
    expect(oneHoldingPlusOutward).not.toContain(one.pointer);
    // The dialog passes every link its check keeps (links only, never the files a link points
    // to), and the App forwards it.
    const dialogSource = readFileSync(new URL("../views/DeleteFilesDialog.tsx", import.meta.url), "utf8") as string;
    expect(dialogSource).toContain("const linksKept = keptLinks(kept);");
    const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(appSource).toContain("deletePastLink={links.deletePastLink} linksKept={links.linksKept} />");
    expect(askSource).not.toMatch(/LINK_HOLD_SECOND_OPINION_COPY\.|aria-label="/);
  });

  // Adversarial review of 26 Sep 2026: every file a link holds stays as "a link points here"
  // (linkTarget), and counting every staying entry made one link and 40 files read as "links".
  it("counts only the links that stay, so one link keeping 40 files says the link", () => {
    const groups = (...counts: Array<[DeleteCheck["kept"][number]["reason"], number]>) =>
      counts.map(([reason, count]) => ({ reason, count, examples: [] }));
    expect(keptLinks(groups(["linkTarget", 40], ["link", 1]))).toBe(1);
    expect(keptLinks(groups(["link", 1], ["unreadLink", 2], ["cloudOnly", 3], ["insideLink", 4], ["besideUnreadLink", 5], ["private", 6]))).toBe(3);
    expect(keptLinks([])).toBe(0);
    // The check below keeps 1 link and the 40 files it holds (41 staying entries in all).
    const held = check("backupThenDelete");
    expect(held.stayingLinksTotal).toBe(41);
    const seen: DeleteLinkHoldPlace[] = [];
    const html = render({
      initialChecks: { backupThenDelete: held },
      secondOpinion: (_mode, place) => {
        seen.push(place);
        return createElement(LinkHoldSecondOpinion, {
          context: { kind: "reviewDeleteLinks", planJobId: "plan-5", mode: "backupThenDelete" },
          linkHold: place.linkHold as DeleteLinkHold,
          deletePastLink: place.deletePastLink,
          linksKept: place.linksKept
        });
      }
    });
    expect(seen.at(-1)?.linksKept).toBe(1);
    expect(html).toContain(linkHoldSecondOpinionCopy(1).pointer);
    expect(html).not.toContain(linkHoldSecondOpinionCopy(2).pointer);
  });
});

describe("the backup and the record of a delete past a link hold", () => {
  it("asks for the backup that claims the local approval only when past the hold", async () => {
    const purposes: unknown[] = [];
    const api = {
      mutationBackupStart: (...args: unknown[]) => { purposes.push(args[6]); return Promise.resolve({ backupId: 1, verified: true }); }
    } as unknown as ReviewDeleteApi;
    const wired = reviewDeleteDepsFromApi(api);
    await wired.backupStart(plan, "D:\Backups", false, "t");
    await wired.backupStart(plan, "D:\Backups", false, "t", true);
    expect(purposes).toEqual(["delete", "deletePastLinkHold"]);
  });

  it("backs up and checks past the hold together, or neither", async () => {
    const seen: unknown[][] = [];
    const flowDeps: ReviewDeleteDeps = {
      ...deps,
      issueBackupToken: async () => "t",
      backupStart: async (...args: unknown[]) => { seen.push(["backup", ...args.slice(4)]); return { backupId: 9, verified: true } as never; },
      check: async (...args: unknown[]) => { seen.push(["check", ...args.slice(2)]); return check("backupThenDelete"); }
    };
    await backUpForDelete(flowDeps, plan, "D:\Backups", false, true);
    await backUpForDelete(flowDeps, plan, "D:\Backups", false);
    expect(seen).toEqual([["backup", true], ["check", 9, true], ["backup"], ["check", 9]]);
  });

  it("says in Past actions that the links stayed after the local approval", () => {
    const operation = {
      kind: "delete_no_backup",
      status: "completed",
      reviewDelete: {
        mode: "noBackup" as const,
        targetRoot: "C:\app\node_modules",
        doneFiles: 40,
        linkHoldPass: { linksKept: 1, answeredBy: "Jev", answeredAt: "2026-09-25T20:00:00+00:00" }
      }
    };
    // A record an older version made after an AI's Yes says so; it never recorded a local approval.
    expect(reviewDeleteOperationTitle(operation)).toBe("Delete permanently, no backup · C:\app\node_modules · 40 files · 1 link kept; deleted after Jev answered Yes in an older version of Code Hangar");
    const local = { ...operation, reviewDelete: { ...operation.reviewDelete, linkHoldPass: { linksKept: 2, answeredBy: "You (local decision)", answeredAt: "2026-10-12T20:00:00+00:00" } } };
    expect(reviewDeleteOperationTitle(local)).toBe("Delete permanently, no backup · C:\app\node_modules · 40 files · 2 links kept; deleted after your local approval");
    expect(reviewDeleteOperationTitle({ ...operation, reviewDelete: { ...operation.reviewDelete, linkHoldPass: null } })).not.toContain("Second opinion");
  });
});

// Live QA of 25 Sep 2026: the hold must reach the dialog from a real scan. The check below is
// the counts-only check the backend returns for a scanned project whose junction lib\self
// points back to it (pinned field by field in crates/hangar-api/src/delete_flow_scan_tests.rs).
describe("a scanned junction reaches the dialog as a link hold", () => {
  const scannedHold: DeleteLinkHold = {
    links: [{ path: "lib\\self", target: "C:\\Temp\\linked", levelsAbove: 0 }],
    linksTotal: 1,
    unread: 0,
    passable: true,
    passed: false
  };
  const scannedPlan = {
    ...plan,
    target: { nodeId: 3, kind: "project", displayName: "linked", path: "C:\\Temp\\linked" },
    mutationScope: { fileCount: 3, fileBytes: 60, protectedFileCount: 0, protectedFileBytes: 0, retainedCount: 1, retainedPaths: ["lib/self"], unlistedFolderCount: 0, unlistedFolderPaths: [], linkCount: 1 }
  } as unknown as OperationPlan;
  const scannedCheck = check("backupThenDelete", { kept: [], stayingLinks: [], stayingLinksTotal: 0, linkHold: scannedHold });

  it("explains the hold (both editions) and hands the same hold to the Second opinion slot", () => {
    const seen: DeleteLinkHoldPlace[] = [];
    const html = render({
      plan: scannedPlan,
      target: { name: "linked", kind: "project", path: "C:\\Temp\\linked" },
      initialChecks: { backupThenDelete: scannedCheck },
      secondOpinion: (_mode, place) => { seen.push(place); return createElement("p", null, "slot"); }
    });
    expect(html).toContain("Nothing here will be deleted: a link points back to this folder.");
    expect(html).toContain("<code>lib\\self</code> points to this folder itself");
    expect(seen.at(-1)?.linkHold).toEqual(scannedHold);
    const local = render({ plan: scannedPlan, target: { name: "linked", kind: "project", path: "C:\\Temp\\linked" }, initialChecks: { backupThenDelete: scannedCheck } });
    expect(local).toContain("Nothing here will be deleted: a link points back to this folder.");
    assertNoAi("Local dialog", local.replace(/<[^>]+>/g, " "));
  });

  it("offers node_modules with its own tick when the whole project is checked, off by default", () => {
    const wholeProject = {
      ...scannedPlan,
      mutationScope: { fileCount: 2, fileBytes: 38, protectedFileCount: 0, protectedFileBytes: 0, retainedCount: 1, retainedPaths: ["node_modules"], unlistedFolderCount: 1, unlistedFolderPaths: ["node_modules"], linkCount: 0 }
    } as unknown as OperationPlan;
    const ready = check("backupThenDelete", { kept: [], stayingLinks: [], stayingLinksTotal: 0, linkHold: null, ready: { files: 2, folders: 1, bytes: 38, items: 2 } });
    const html = render({ plan: wholeProject, target: { name: "linkhold", kind: "project", path: "C:\\Temp\\linkhold" }, initialChecks: { backupThenDelete: ready } });
    // The title carries its hover explanation (<Term>).
    expect(html).toMatch(/<legend><span class="term" tabindex="0" data-help="[^"]+"[^>]*>Folders kept as one item<\/span>/);
    expect(html).toContain("node_modules is a folder that tools usually rebuild. For example, npm install rebuilds node_modules. Code Hangar lists its files only if you include it.");
    expect(html).toContain('<input type="checkbox"/><span>Include package and build folders</span>');
    expect(html).not.toContain("Include the Git history");
    expect(html).not.toContain("Nothing here will be deleted");
  });
});
