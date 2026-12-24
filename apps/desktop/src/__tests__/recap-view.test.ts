import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";

import { fixtureApi } from "../fixtures";
import type { SessionDiscoveryCandidate } from "../types";
import { parseRecapAiSections } from "../views/RecapAiLayer";
import { markReviewedErrorText, nextRecapFileLimit, nextReviewInboxItem, recapLoadErrorTitle, recapReviewedFooterText, recapSessionsKey, recapWaitsForReviewMark, RECAP_CHECKING_AGAIN, RecapChangeSet, recapChoiceKey, RecapView, reviewCheckpointSavedMessage } from "../views/RecapView";
import { pendingRecapConversation, recapConversationKey, requestRecapConversation } from "../projectFlow";
import { projectViewLabel, projectViewPrefersWideCanvas } from "../workspaceRoute";

const session: SessionDiscoveryCandidate = {
  path: "fixture://codex/sessions/link-the-readme.jsonl",
  displayName: "Link the README to the other pages",
  sourceKind: "codex",
  sourceLabel: "Codex",
  sessionKind: "Codex session",
  confidence: "high",
  linkedProjectPaths: ["fixture://project"],
  linkedRegisteredProjectIds: [1],
  association: "registered_project",
  modifiedMs: 123
};
const recapSource = readFileSync(new URL("../views/RecapView.tsx", import.meta.url), "utf8");
const recapAiSource = readFileSync(new URL("../views/RecapAiLayer.tsx", import.meta.url), "utf8");
const beginnerHelpSource = readFileSync(new URL("../BeginnerHelp.tsx", import.meta.url), "utf8");
const apiSource = readFileSync(new URL("../api.ts", import.meta.url), "utf8");
const connectorSource = readFileSync(new URL("../connectorApi.ts", import.meta.url), "utf8");
const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8");
const recapAiStyles = readFileSync(new URL("../views/recap-ai.css", import.meta.url), "utf8");

describe("project recap", () => {
  it("starts a separate review component when the person moves to the next project", () => {
    const renderRecap = (id: number) => RecapView({
      projectId: id, sessions: [], onOpenSession: () => undefined
    });
    expect(renderRecap(1).key).toBe("1");
    expect(renderRecap(2).key).toBe("2");
  });

  it("keeps large file recaps progressive while retaining an explicit show-all path", () => {
    expect(nextRecapFileLimit(20, 73)).toBe(40);
    expect(nextRecapFileLimit(60, 73)).toBe(73);
  });

  it("treats What changed as a wide project workspace", () => {
    expect(projectViewLabel("recap")).toBe("What changed");
    expect(projectViewPrefersWideCanvas("recap")).toBe(true);
  });

  it("states the evidence boundary before loading a session", () => {
    const html = renderToStaticMarkup(createElement(RecapView, {
      projectId: 1,
      sessions: [session],
      onOpenSession: vi.fn()
    }));

    expect(html).toContain("See what your AI tools changed, in plain language");
    expect(html).toContain("<strong>Read-only.</strong>");
    expect(html).toContain("Nothing here can commit, push, change a branch");
    expect(html).toContain("Link the README to the other pages");
    expect(html).toContain("New since you last reviewed");
    expect(html).toContain("Mark as reviewed");
    expect(html).not.toContain("I&#x27;ve reviewed this");
    expect(html).toContain("Changes Git can see");
    expect(html).toContain("AI conversations");
    expect(beginnerHelpSource).toContain("A commit is a named snapshot");
    expect(beginnerHelpSource).toContain("does not commit, push or change branches");
  });

  it("provides representative deterministic diff evidence in fixture mode", async () => {
    const result = await fixtureApi.sessionChangeSet(session.path);

    expect(result.coverage.level).toBe("full");
    expect(result.files).toHaveLength(1);
    expect(result.files[0].path).toBe("README.md");
    expect(result.files[0].edits[0].request).toContain("Link the README");
    expect(result.files[0].edits[0].reality?.status).toBe("applied");
    expect(result.addedLines).toBe(1);
    expect(result.removedLines).toBe(1);
  });

  it("renders the honest coverage banner and recorded request before the diff", async () => {
    const result = await fixtureApi.sessionChangeSet(session.path);
    const html = renderToStaticMarkup(createElement(RecapChangeSet, { changeSet: result }));

    expect(html).toContain("recap-coverage coverage-full");
    expect(html).toContain(result.coverage.label);
    expect(html).toContain(result.coverage.note);
    expect(html).toContain("You asked");
    expect(html).toContain("Link the README to the other pages in this project.");
    expect(html).toContain("+1");
    expect(html).toContain("-1");
  });

  it("keeps checkpoint, fused evidence, ledger and per-edit reality visible in the contract", () => {
    expect(recapSource).toContain("markProjectReviewed");
    expect(recapSource).toContain("All sources together");
    expect(recapSource).toContain("retainedLedger");
    expect(recapSource).toContain("edit.reality");
    expect(apiSource).toContain('"project_recap"');
    expect(apiSource).toContain('"project_review_ledger"');
    expect(apiSource).toContain('"project_review_receipt_export"');
    expect(recapSource).toContain("Save a summary to share");
    expect(recapSource).toContain("How Code Hangar worked this out");
    expect(recapSource).toContain("Show technical source");
  });

  it("confirms the saved review boundary and explains the next new-changes scope", () => {
    const message = reviewCheckpointSavedMessage("2026-08-23T12:00:00.000Z");

    expect(message).toContain("Marked as reviewed");
    expect(message).toContain("“New since you last reviewed” starts after this point");
  });

  it("asks for the changes as soon as the review mark is known, without waiting for the saved reviews", () => {
    const asked = recapSource.slice(recapSource.indexOf("setCheckpointLoaded(false);"), recapSource.indexOf("// A mark can finish after Next"));
    expect(asked).toContain("void api.projectReviewCheckpoint(projectId)");
    expect(asked).toContain("void api.projectReviewLedger(projectId, 100).catch(() => null)");
    expect(asked).not.toContain("Promise.all");
    // Only the mark's own request ends the wait.
    expect(asked.indexOf("setCheckpointLoaded(true)")).toBeLessThan(asked.indexOf("api.projectReviewLedger"));
    expect(asked.split("setCheckpointLoaded(true)")).toHaveLength(2);
  });

  it("keeps what is shown only while the same choice is read again", () => {
    const shown = { scope: "since", selectedKey: "combined", reviewedAt: "2026-09-01T00:00:00Z", retry: 0 } as const;
    expect(recapChoiceKey({ ...shown })).toBe(recapChoiceKey(shown));
    for (const other of [
      { ...shown, scope: "all" as const },
      { ...shown, selectedKey: "git" },
      { ...shown, selectedKey: "session:codex:fixture://a.jsonl" },
      { ...shown, reviewedAt: "2026-09-02T00:00:00Z" },
      { ...shown, reviewedAt: undefined },
      { ...shown, retry: 1 }
    ]) {
      expect(recapChoiceKey(other)).not.toBe(recapChoiceKey(shown));
    }
    // Everything found is asked for before the mark is read: the mark arriving is no other choice.
    const everything = { scope: "all", selectedKey: "combined", retry: 0 } as const;
    expect(recapChoiceKey({ ...everything, reviewedAt: "2026-09-01T00:00:00Z" })).toBe(recapChoiceKey(everything));
    expect(recapSource).toContain("if (shownChoice.current !== choice) setChangeSet(null);");
  });

  it("says that shown changes are being read again, and holds back what needs the new ones", () => {
    expect(RECAP_CHECKING_AGAIN.title).toBe("Reading these changes again…");
    expect(RECAP_CHECKING_AGAIN.note).toContain("from before that");
    expect(RECAP_CHECKING_AGAIN.note).toContain("Mark as reviewed waits");
    expect(recapSource).toContain("const checkingAgain = loading && changeSet !== null;");
    // Both Mark as reviewed buttons, and Explain these changes with AI: no preview, nothing to send.
    expect(recapSource.split("disabled={markingReviewed || checkingAgain}")).toHaveLength(3);
    expect(recapSource).not.toContain("disabled={markingReviewed}");
    expect(recapSource).toContain("checkingAgain={checkingAgain}");
    expect(recapAiSource).toContain("if (!open || checkingAgain) return");
    // What the scans saw is asked again with the new answer, as it was when the page went blank.
    expect(recapSource).toContain("<ScanSeenChanges projectId={projectId} shownWith={changeSet} />");
    expect(recapSource).toContain("}, [projectId, shownWith]);");
  });

  it("names the error after what was being loaded instead of always blaming a session", () => {
    expect(recapLoadErrorTitle("combined")).toBe("Couldn’t load these changes");
    expect(recapLoadErrorTitle("git")).toBe("Couldn’t read the changes Git can see");
    expect(recapLoadErrorTitle("session:codex:fixture://a.jsonl")).toBe("Couldn’t load this conversation’s changes");
    expect(recapLoadErrorTitle("ledger:4")).toBe("Couldn’t load this saved review");
    expect(recapSource).not.toContain("Could not reconstruct this session");
  });

  it("says a failed Mark as reviewed couldn't mark the project, apart from load errors", () => {
    expect(markReviewedErrorText("The database is locked.")).toBe("Couldn’t mark this project as reviewed: The database is locked.");
    expect(markReviewedErrorText("  ")).toBe("Couldn’t mark this project as reviewed.");
    const body = recapSource.slice(recapSource.indexOf("async function markReviewed"), recapSource.indexOf("async function exportReviewReceipt"));
    // The load error box (Couldn't load these changes + Try again) is no longer fed by a failed mark.
    expect(body).not.toContain("setError(");
    expect(body).toContain("setReviewError({ message: String(reason), where });");
    expect(recapSource).toContain('reviewError?.where === "header" ? <small className="recap-review-error" role="alert">{markReviewedErrorText(reviewError.message)}</small>');
    expect(recapSource).toContain('reviewError?.where === "footer" ? <small className="recap-review-error" role="alert">{markReviewedErrorText(reviewError.message)}</small>');
  });

  it("offers the next project with new AI work after this one, never the current project", () => {
    const project = (id: number, name: string) => ({ id, name, path: `fixture://${name}`, source: "fixture", contextCount: 0, pinned: false, scanState: "scanned" as const });
    const sessionFor = (projectId: number, modifiedMs: number) => ({ ...session, path: `fixture://p${projectId}-${modifiedMs}.jsonl`, linkedRegisteredProjectIds: [projectId], modifiedMs });
    const groups = [
      { project: project(1, "Current"), sessions: [sessionFor(1, 900)] },
      { project: project(2, "Older"), sessions: [sessionFor(2, 100)] },
      { project: project(3, "Newer"), sessions: [sessionFor(3, 500), sessionFor(3, 600)] }
    ];
    expect(nextReviewInboxItem(groups, [], 1)).toMatchObject({ project: { id: 3 }, unreviewedCount: 2 });
    const reviewed = [2, 3].map((projectId) => ({ projectId, reviewedAt: "2026-09-01T00:00:00Z", sessionCutoffMs: 1000 }));
    expect(nextReviewInboxItem(groups, reviewed, 1)).toBeNull();
  });

  it("says all caught up after marking only when the conversation list and review marks back it up", () => {
    const caughtUp = "You’re all caught up with the conversations Code Hangar has found.";
    expect(recapReviewedFooterText({ hasNext: false, inboxAvailable: true, inboxComplete: true })).toBe(caughtUp);
    // A partial, cached, restoring or failed list, or review marks that failed to
    // load, never turns an empty "next" into an all-clear.
    const incomplete = recapReviewedFooterText({ hasNext: false, inboxAvailable: true, inboxComplete: false });
    expect(incomplete).not.toContain("caught up");
    expect(incomplete).toContain("may still have new AI work");
    // Viewer looks up no conversations, so it says nothing about other projects.
    const viewer = recapReviewedFooterText({ hasNext: false, inboxAvailable: false, inboxComplete: false });
    expect(viewer).not.toContain("caught up");
    expect(viewer).not.toContain("Other projects");
    expect(recapReviewedFooterText({ hasNext: true, inboxAvailable: true, inboxComplete: false })).not.toContain("caught up");
    // The view feeds it the list state and whether every project's marks loaded.
    expect(recapSource).toContain("inboxComplete: flow.reviewListComplete === true && (!hasReviewGroups || allCheckpoints !== null)");
    expect(recapSource).not.toContain(": \"You’re all caught up with the conversations Code Hangar has found.\"}");
  });

  it("hands one conversation from the reader to What changed of its own project only", () => {
    const key = recapConversationKey(session);
    expect(key).toBe("codex:fixture://codex/sessions/link-the-readme.jsonl");
    requestRecapConversation(1, key, 1_000);
    expect(pendingRecapConversation(2, 1_000)).toBeNull();
    expect(pendingRecapConversation(1, 2_000)).toBe(key);
    expect(pendingRecapConversation(1, 60_000)).toBeNull();
  });

  it("renders structured change narration and preserves an unstructured small-model response", () => {
    const sections = parseRecapAiSections("[story]\n- Changed the label.\n[unknowns]\n- Shell activity is not visible.");
    expect(sections.map((section) => section.key)).toEqual(["story", "unknowns"]);
    expect(sections[0].lines[0]).toBe("Changed the label.");
    expect(parseRecapAiSections("A small local model returned plain text."))
      .toEqual([{ key: "response", title: "AI answer", lines: ["A small local model returned plain text."] }]);
  });

  it("keeps retrospective AI commands in the connector-only module", () => {
    for (const command of [
      "ai_change_set_preview",
      "ai_narrate_session_changes",
      "ai_explain_change",
      "ai_review_change_set"
    ]) {
      expect(connectorSource).toContain(`\"${command}\"`);
      expect(apiSource).not.toContain(`\"${command}\"`);
    }
    expect(recapAiSource).toContain("checked characters");
    expect(recapSource).toContain("edit.reality");
    expect(recapSource).not.toContain("Plain-language guide");
    expect(recapSource).not.toContain("aiNarrateSessionChanges");
  });

  it("makes the connector explanation prominent and binds it to the selected evidence scope", () => {
    // Starts as one closed row above the files and opens only when the person opens it:
    // the change shows first.
    expect(recapAiSource).not.toContain('config.mode !== "off");');
    expect(recapAiSource).toContain("const [localOpen, setLocalOpen] = useState(false);");
    expect(recapAiSource).toContain('"Off. Set it up in Settings › AI assistance."');
    expect(recapAiSource).toContain("Explain these changes with AI");
    expect(recapAiSource).toContain("Explain with AI isn't set up yet");
    expect(recapAiSource).toContain("(sends now)");
    expect(recapAiSource).toContain("sourceMode");
    expect(connectorSource).toContain("sourceMode: RecapAiSourceMode");
    expect(connectorSource).toContain("{ projectId, sessionPaths, sourceMode");
    expect(recapSource).toContain('selectedKey === "git" ? "git" : "combined"');
  });

  it("never hides What changed prose or paths behind a silent ellipsis", () => {
    const recapCss = styles.slice(styles.indexOf(".recap-home"), styles.indexOf(".overview-recap-queue"));
    expect(recapCss).not.toContain("text-overflow: ellipsis");
    expect(recapAiStyles).not.toContain("text-overflow: ellipsis");
    expect(recapSource).toContain("ExpandableText");
    expect(recapSource).toContain("Show the full request");
  });
});

describe("What changed asks for its changes once", () => {
  it("waits for the last review mark before asking for what is new since then", () => {
    // Asking first would read every conversation, then ask again for the newer ones only.
    expect(recapWaitsForReviewMark("since", false)).toBe(true);
    expect(recapWaitsForReviewMark("since", true)).toBe(false);
    // Everything found needs no mark.
    expect(recapWaitsForReviewMark("all", false)).toBe(false);
  });

  it("asks again only when the conversations themselves change", () => {
    const first = [{ path: "C:/a.jsonl", modifiedMs: 10 }, { path: "C:/b.jsonl", modifiedMs: 20 }];
    // The session list is rebuilt after every scan: same conversations, new array, same key.
    expect(recapSessionsKey(first.map((item) => ({ ...item })))).toBe(recapSessionsKey(first));
    // A conversation that grew, a new one, or one that left the list changes it.
    expect(recapSessionsKey([{ ...first[0], modifiedMs: 11 }, first[1]])).not.toBe(recapSessionsKey(first));
    expect(recapSessionsKey([...first, { path: "C:/c.jsonl", modifiedMs: 30 }])).not.toBe(recapSessionsKey(first));
    expect(recapSessionsKey([first[0]])).not.toBe(recapSessionsKey(first));
    expect(recapSessionsKey([{ path: "C:/a.jsonl" }])).toBe("C:/a.jsonl|");
  });

  it("keys the request on those values, never on the arrays that hold them", () => {
    expect(recapSource).toContain("}, [projectId, retry, scope, scopedSessionsKey, selectedKey, selectedLedgerId, selectedSessionKey, waitingForCheckpoint]);");
    expect(recapSource).not.toContain("}, [projectId, retry, scope, scopedSessions, selectedKey, selectedLedger, selectedSession]);");
    expect(recapSource).toContain("if (waitingForCheckpoint) {");
  });
});
