import { memo, Suspense, useContext, useEffect, useMemo, useRef, useState, type ComponentType, type MouseEvent, type ReactNode } from "react";
import { AlertTriangle, ArrowRight, CheckCircle2, Download, FileDiff, GitBranch, History, MessageSquare, RefreshCcw, ShieldCheck, Sparkles } from "lucide-react";

import { api } from "../api";
import { conversationSourceLabel } from "../app-meta";
import { ConceptHelp } from "../BeginnerHelp";
import { Term } from "../Term";
import { TERM_HELP } from "../termHelp";
import { clearRecapConversationRequest, pendingRecapConversation, ProjectFlowContext, recapConversationKey } from "../projectFlow";
import { sessionsSinceReview } from "../reviewCheckpoint";
import type { FileChangeEvent, ProjectReviewCheckpoint, RecapAiSourceMode, ReviewLedgerEntry, SessionChangeSet, SessionDiscoveryCandidate, SessionDiffLine } from "../types";
import { ExpandableText, SuccessPulse } from "../ui";
import { buildReviewInboxItems, type ReviewInboxItem, type ReviewProjectGroup } from "./OverviewView";

export type RecapDetailLayer = ComponentType<{
  projectId: number;
  sessionPaths: string[];
  sourceMode: RecapAiSourceMode;
  changeSet: SessionChangeSet;
  /** These changes are being read again: explaining them waits for the new ones. */
  checkingAgain?: boolean;
  /** Explain these changes with AI starts closed; once the person opens it, it stays
   * open while they stay on this project's What changed, across sources and scopes. */
  aiPanelOpen?: boolean;
  onAiPanelOpenChange?: (open: boolean) => void;
}>;

/** A line total as a plain count: never negative, never fractional. */
export function lineCount(value: number) {
  return Number.isFinite(value) ? Math.max(0, Math.trunc(value)) : 0;
}

/** "line" for exactly one, "lines" otherwise (including 0). */
export function lineWord(value: number) {
  return lineCount(value) === 1 ? "line" : "lines";
}

function sessionKey(session: SessionDiscoveryCandidate) {
  return recapConversationKey(session);
}

function sourceLabel(session: SessionDiscoveryCandidate) {
  return conversationSourceLabel(session.sourceLabel || session.sourceKind || "AI conversation");
}

function lineNumber(line: SessionDiffLine) {
  if (line.kind === "added") return line.newLine ?? "";
  return line.oldLine ?? line.newLine ?? "";
}

function realityTitle(reality: { note: string; observedMs?: number | null }) {
  return reality.observedMs
    ? `${reality.note} Checked ${new Date(reality.observedMs).toLocaleString()}.`
    : reality.note;
}

// Worked out by comparing text, so the undone case keeps "looks".
function friendlyRealityLabel(status: string, fallback: string) {
  switch (status) {
    case "applied": return "Still in the file";
    case "reverted": return "Looks undone";
    case "drifted": return "Changed again since";
    case "file_missing": return "File is gone";
    case "unverified": return "Couldn’t check";
    default: return fallback;
  }
}

function friendlyEditSummary(summary: string) {
  if (/recorded (file )?patch/i.test(summary)) return "A group of lines was changed";
  if (/recorded.*diff/i.test(summary)) return "A before-and-after change was recorded";
  return summary;
}

/**
 * Where a change came from, by its backend source (session_changes.rs: the Git arms write
 * "Git commits since last review", "Git staged diff", "Git working tree diff" and
 * "Git status"; edit_snapshot.rs writes "Code Hangar verified write"; a conversation writes
 * its tool's name). The raw source stays under Show technical source.
 */
export function editOrigin(source: string): "git" | "code-hangar" | "conversation" {
  const own = ownEditSource(source);
  if (/^Git\b/.test(own)) return "git";
  if (own === "Code Hangar verified write") return "code-hangar";
  return "conversation";
}

/**
 * The edit's own source. "All changes together" puts the source's name in front
 * (project_review.rs: "Local Git · Git working tree diff"), so the last part is the one
 * the backend arm wrote.
 */
function ownEditSource(source: string) {
  return source.split(" · ").at(-1)?.trim() ?? "";
}

export function friendlyEditSource(source: string) {
  const trimmed = source.trim();
  switch (ownEditSource(trimmed)) {
    case "Git working tree diff": return "From Git: changes not in a commit yet";
    case "Git staged diff": return "From Git: changes ready for the next commit";
    case "Git commits since last review": return "From Git: commits since your last review";
    case "Git status": return "From Git";
    case "Code Hangar verified write": return "Saved in Code Hangar";
  }
  if (editOrigin(trimmed) === "git") return "From Git";
  const tool = trimmed.split(/[·:]/)[0]?.trim();
  return tool ? `Recorded by ${tool}` : "Recorded in an AI conversation";
}

/** How the change was read, true for where it came from (Git isn't an AI tool). */
export function friendlyConfidence(confidence?: string | null, source = "") {
  const origin = editOrigin(source);
  switch (confidence) {
    case "observed":
      return origin === "git"
        ? "Read from Git on this PC"
        : origin === "code-hangar"
          ? "Read from Code Hangar's own record of the edit"
          : "Read straight from what your AI tool saved";
    case "retained": return "Saved from an earlier review";
    case "inferred": return "Pieced together from incomplete sources";
    default: return confidence ? `Source label: ${confidence}` : null;
  }
}

function coverageCopy(level: string, editCount: number) {
  if (level === "full") {
    return {
      title: "All sources read",
      note: "Code Hangar could read every source it checked for this view."
    };
  }
  if (level === "none") {
    return {
      title: "No changes found in the sources",
      note: "This doesn’t prove nothing changed. The sources Code Hangar could read didn’t record any changes it can show."
    };
  }
  return {
    title: "Some sources couldn’t be read",
    // With nothing found, "found changes" next to a 0 would contradict itself.
    note: editCount > 0
      ? "Code Hangar found changes, but some conversations, Git details or earlier reviews were incomplete. Treat this as a guide, not the full history."
      : "Code Hangar found no changes in what it could read, but some conversations, Git details or earlier reviews were incomplete, so changes may be missing."
  };
}

/**
 * The backend's coverage label, said as the sentence the evidence "?" uses,
 * instead of a raw "Technical label: Some sources couldn't be read" line.
 * A label this doesn't know is still shown, as a plain sentence.
 */
export function coverageLabelSentence(label: string) {
  const plain = label.trim().replace(/’/g, "'");
  if (plain === "All sources read") return "“All sources read” means every source could be opened.";
  if (plain === "Some sources couldn't be read") return "“Some sources couldn’t be read” means the list may be missing changes.";
  if (plain === "Direct edits only") return "“Direct edits only” means every source was read, but at least one records only direct file edits.";
  if (plain === "No recorded changes found") return "“No recorded changes found” means the sources Code Hangar read recorded no file changes.";
  return `What Code Hangar could read: ${label.trim().replace(/[.]$/, "")}.`;
}

function sessionDate(session: SessionDiscoveryCandidate) {
  return session.modifiedMs ? new Date(session.modifiedMs).toLocaleDateString() : "No date";
}

/**
 * Which conversations a What changed request reads, as one string: their paths and the
 * time each was last saved. The request is repeated only when this changes, so a rebuilt
 * list of the same conversations (after any scan) costs nothing, and a conversation that
 * grew is read again.
 */
export function recapSessionsKey(sessions: ReadonlyArray<Pick<SessionDiscoveryCandidate, "path" | "modifiedMs">>) {
  return sessions.map((session) => `${session.path}|${session.modifiedMs ?? ""}`).join("\n");
}

/** "New since you last reviewed" can't be asked for before the last review mark is read. */
export function recapWaitsForReviewMark(scope: "since" | "all", reviewMarkLoaded: boolean) {
  return scope === "since" && !reviewMarkLoaded;
}

/**
 * The choice that the changes on screen answer. While it stays the same, a new reading is only
 * about conversations that grew or came in, so what is shown stays until that reading ends.
 */
export function recapChoiceKey(choice: { scope: "since" | "all"; selectedKey: string; reviewedAt?: string; retry: number }) {
  // Everything found doesn't wait for the review mark, so there the mark can arrive later.
  const from = choice.scope === "since" ? choice.reviewedAt ?? "" : "";
  return [choice.scope, choice.selectedKey, from, choice.retry].join("|");
}

/** Shown above changes that stay on screen while they are read again. */
export const RECAP_CHECKING_AGAIN = {
  title: "Reading these changes again…",
  note: "The AI conversations of this project changed. What you see below is from before that, and Mark as reviewed waits until this is done."
} as const;

const RECAP_SESSION_PAGE_SIZE = 30;

export function reviewCheckpointSavedMessage(reviewedAt: string) {
  return `Marked as reviewed on ${new Date(reviewedAt).toLocaleString()}. From now on, “New since you last reviewed” starts after this point.`;
}

/** What a failed Mark as reviewed says: what failed, then why. */
export function markReviewedErrorText(reason: string) {
  const why = reason.trim();
  return why
    ? `Couldn’t mark this project as reviewed: ${why}`
    : "Couldn’t mark this project as reviewed.";
}

/** Heading of the error box, named after what was being loaded. */
export function recapLoadErrorTitle(selectedKey: string) {
  if (selectedKey === "git") return "Couldn’t read the changes Git can see";
  if (selectedKey.startsWith("session:")) return "Couldn’t load this conversation’s changes";
  if (selectedKey.startsWith("ledger:")) return "Couldn’t load this saved review";
  return "Couldn’t load these changes";
}

/** The next project with new AI work, for the "Next" button after marking this one reviewed. */
export function nextReviewInboxItem(
  groups: ReviewProjectGroup[],
  checkpoints: ProjectReviewCheckpoint[],
  currentProjectId: number
): ReviewInboxItem | null {
  return buildReviewInboxItems(groups, checkpoints).find((item) => item.project.id !== currentProjectId) ?? null;
}

/**
 * The footer line after Mark as reviewed. "All caught up" is said only when it can
 * be backed up: the conversation list is complete and current and every project's
 * review marks loaded. Otherwise an empty "next" isn't proof that nothing is new.
 */
export function recapReviewedFooterText(state: {
  /** Another project with new AI work was found. */
  hasNext: boolean;
  /** This workspace knows about other projects' AI work at all (not in Viewer). */
  inboxAvailable: boolean;
  /** The conversation list is complete and current, and the review marks loaded. */
  inboxComplete: boolean;
}) {
  if (state.hasNext) return "Next, look at the next project with new AI work.";
  if (!state.inboxAvailable) return "Next time, only newer AI work shows up here.";
  if (state.inboxComplete) return "You’re all caught up with the conversations Code Hangar has found.";
  return "Other projects may still have new AI work. See New AI work to review on the Overview.";
}

function RecapSessionGroup({
  label,
  items,
  defaultOpen,
  selectedKey,
  onSelect,
  onContextMenu
}: {
  label: string;
  items: SessionDiscoveryCandidate[];
  defaultOpen: boolean;
  selectedKey: string;
  onSelect: (key: string) => void;
  onContextMenu?: (session: SessionDiscoveryCandidate, event: MouseEvent<HTMLElement>) => void;
}) {
  const [open, setOpen] = useState(defaultOpen);
  const [limit, setLimit] = useState(RECAP_SESSION_PAGE_SIZE);
  useEffect(() => setLimit(RECAP_SESSION_PAGE_SIZE), [items]);
  const visibleItems = items.slice(0, limit);
  return (
    <details className="recap-session-app-group" open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary data-help={`Show or hide the ${items.length} conversation${items.length === 1 ? "" : "s"} from ${label}.`}><span>{label}</span><small>{items.length} conversation{items.length === 1 ? "" : "s"}</small></summary>
      {open ? (
        <div>
          {visibleItems.map((session) => {
            const key = `session:${sessionKey(session)}`;
            return (
              <button type="button" className={selectedKey === key ? "active" : ""} key={key} onClick={() => onSelect(key)} onContextMenu={onContextMenu ? (event) => onContextMenu(session, event) : undefined} data-help="See the changes this conversation recorded. Right-click to open the conversation, show its file or copy its path.">
                <MessageSquare size={15} />
                <span><strong>{session.displayName}</strong><small>{sessionDate(session)}</small></span>
              </button>
            );
          })}
          {visibleItems.length < items.length ? (
            <div className="progressive-list-controls recap-session-controls">
              <span>Showing {visibleItems.length} of {items.length}</span>
              <button type="button" onClick={() => setLimit((current) => Math.min(items.length, current + RECAP_SESSION_PAGE_SIZE))} data-help={`Show the next ${RECAP_SESSION_PAGE_SIZE} conversations from ${label}.`}>Load more</button>
              <button type="button" onClick={() => setLimit(items.length)} data-help={`Show all ${items.length} conversations from ${label}.`}>Show all</button>
            </div>
          ) : null}
        </div>
      ) : null}
    </details>
  );
}

const REVIEW_CHECKPOINT_SAVED = "code-hangar:review-checkpoint-saved";

interface RecapViewProps {
  projectId: number;
  sessions: SessionDiscoveryCandidate[];
  onOpenSession: (session: SessionDiscoveryCandidate) => void;
  onSessionContextMenu?: (session: SessionDiscoveryCandidate, event: MouseEvent<HTMLElement>) => void;
  DetailLayer?: RecapDetailLayer;
}

export function RecapView(props: RecapViewProps) {
  return <ProjectRecap key={props.projectId} {...props} />;
}

const ProjectRecap = memo(function ProjectRecap({ projectId, sessions, onOpenSession, onSessionContextMenu, DetailLayer }: RecapViewProps) {
  const orderedSessions = useMemo(
    () => [...sessions].sort((left, right) => (right.modifiedMs ?? 0) - (left.modifiedMs ?? 0)),
    [sessions]
  );
  // "See what this conversation changed" in the reader opens this tab with that
  // conversation selected (under Everything found, so it is always in the list).
  const requestedConversation = pendingRecapConversation(projectId);
  const [selectedKey, setSelectedKeyState] = useState(() => requestedConversation ? `session:${requestedConversation}` : "combined");
  const [changeSet, setChangeSet] = useState<SessionChangeSet | null>(null);
  // Closed on every visit (ProjectRecap is keyed by project); the person's choice holds
  // for the rest of the visit even though the AI panel remounts per source.
  const [aiPanelOpen, setAiPanelOpen] = useState(false);
  const [checkpoint, setCheckpoint] = useState<ProjectReviewCheckpoint | null>(null);
  // Until the last review mark has been read, "New since you last reviewed" can't know
  // which conversations are new: asking then would read every conversation, then ask again.
  const [checkpointLoaded, setCheckpointLoaded] = useState(false);
  const [ledger, setLedger] = useState<ReviewLedgerEntry[]>([]);
  const [scope, setScopeState] = useState<"since" | "all">(() => requestedConversation ? "all" : "since");
  const flow = useContext(ProjectFlowContext);
  const [checkpointRevision, setCheckpointRevision] = useState(0);
  const [allCheckpoints, setAllCheckpoints] = useState<ProjectReviewCheckpoint[] | null>(null);
  const [markedThisVisit, setMarkedThisVisit] = useState(false);
  // Any choice the person makes replaces a pending request from the reader.
  const setSelectedKey = (key: string) => {
    clearRecapConversationRequest();
    setSelectedKeyState(key);
  };
  const setScope = (next: "since" | "all") => {
    clearRecapConversationRequest();
    setScopeState(next);
  };
  const [loading, setLoading] = useState(false);
  const [markingReviewed, setMarkingReviewed] = useState(false);
  const [exportingReceipt, setExportingReceipt] = useState(false);
  const [receiptStatus, setReceiptStatus] = useState<string | null>(null);
  const [reviewStatus, setReviewStatus] = useState<string | null>(null);
  // The brief tick beside the Mark as reviewed button that was pressed (SuccessPulse).
  const [reviewedPulse, setReviewedPulse] = useState<{ nonce: number; where: "header" | "footer" } | null>(null);
  const [ledgerWarning, setLedgerWarning] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  // A failed Mark as reviewed is not a load error: it gets its own message beside the button pressed.
  const [reviewError, setReviewError] = useState<{ message: string; where: "header" | "footer" } | null>(null);
  const [retry, setRetry] = useState(0);
  const scopedSessions = useMemo(
    () => scope === "all" || !checkpoint
      ? orderedSessions
      : sessionsSinceReview(orderedSessions, checkpoint),
    [checkpoint, orderedSessions, scope]
  );
  const currentPaths = useMemo(
    () => new Set(orderedSessions.map((session) => session.path.toLowerCase())),
    [orderedSessions]
  );
  const retainedLedger = useMemo(
    () => ledger.filter((entry) => !currentPaths.has(entry.sourceRef.toLowerCase()) && !entry.sourceRef.toLowerCase().startsWith("git:")),
    [currentPaths, ledger]
  );
  const sessionGroups = useMemo(() => {
    const groups = new Map<string, SessionDiscoveryCandidate[]>();
    for (const session of scopedSessions) {
      const label = sourceLabel(session);
      groups.set(label, [...(groups.get(label) ?? []), session]);
    }
    return [...groups.entries()]
      .map(([label, items]) => ({ label, items }))
      .sort((left, right) => (right.items[0]?.modifiedMs ?? 0) - (left.items[0]?.modifiedMs ?? 0));
  }, [scopedSessions]);
  const selectedSession = orderedSessions.find((session) => `session:${sessionKey(session)}` === selectedKey) ?? null;
  const selectedLedger = retainedLedger.find((entry) => `ledger:${entry.id}` === selectedKey) ?? null;
  const detailSessionPaths = useMemo(
    () => selectedSession ? [selectedSession.path] : scopedSessions.map((session) => session.path),
    [scopedSessions, selectedSession]
  );
  const detailSourceMode: RecapAiSourceMode = selectedSession ? "session" : selectedKey === "git" ? "git" : "combined";
  // A conversation requested from the reader that this project does not list
  // (for example an agent chat) falls back to the overview instead of a blank title.
  const selectedConversationMissing = selectedKey.startsWith("session:") && !selectedSession;
  useEffect(() => {
    if (selectedConversationMissing) setSelectedKeyState("combined");
  }, [selectedConversationMissing]);

  useEffect(() => {
    let current = true;
    setCheckpointLoaded(false);
    void api.projectReviewCheckpoint(projectId)
      .then((nextCheckpoint) => {
        if (current) setCheckpoint((savedWhileLoading) => savedWhileLoading ?? nextCheckpoint);
      })
      .catch((reason: unknown) => {
        if (current) setError(String(reason));
      })
      .finally(() => {
        if (current) setCheckpointLoaded(true);
      });
    // Asked for on their own: the saved reviews can take many megabytes and only fill the list
    // beside the changes, so the changes don't wait for them.
    void api.projectReviewLedger(projectId, 100).catch(() => null)
      .then((nextLedger) => {
        if (!current) return;
        setLedger(nextLedger ?? []);
        setLedgerWarning(nextLedger === null
          ? "Some reviews saved earlier couldn’t be verified, so they’re hidden. Git and your AI conversations are shown as usual."
          : null);
      });
    return () => { current = false; };
  }, [projectId]);

  // A mark can finish after Next opened another project, or after returning here.
  useEffect(() => {
    const saved = (event: Event) => {
      const mark = (event as CustomEvent<ProjectReviewCheckpoint>).detail;
      if (mark.projectId === projectId) setCheckpoint(mark);
      setCheckpointRevision((value) => value + 1);
    };
    window.addEventListener(REVIEW_CHECKPOINT_SAVED, saved);
    return () => window.removeEventListener(REVIEW_CHECKPOINT_SAVED, saved);
  }, [projectId]);

  // Review marks of every project, so the footer can offer the next one with new AI work.
  const hasReviewGroups = Boolean(flow.reviewProjectGroups?.length);
  useEffect(() => {
    if (!hasReviewGroups) return;
    let current = true;
    void api.projectReviewCheckpoints()
      .then((checkpoints) => {
        if (current) setAllCheckpoints(checkpoints);
      })
      .catch(() => {
        // Without the marks there is no reliable "next" project; the footer just leaves it out.
        if (current) setAllCheckpoints(null);
      });
    return () => { current = false; };
  }, [hasReviewGroups, projectId, checkpointRevision]);
  const nextItem = flow.reviewProjectGroups && allCheckpoints
    ? nextReviewInboxItem(flow.reviewProjectGroups, allCheckpoints, projectId)
    : null;
  const reviewedFooterText = recapReviewedFooterText({
    hasNext: nextItem !== null,
    inboxAvailable: flow.reviewProjectGroups !== undefined,
    // With no project groups there is nothing to look up, so no marks are needed.
    inboxComplete: flow.reviewListComplete === true && (!hasReviewGroups || allCheckpoints !== null)
  });

  // The request depends on WHICH conversations, review and file are chosen, not on the
  // identity of the arrays that hold them: the session list is rebuilt whenever the project
  // list reloads (after any scan), and that must not read every conversation again.
  const scopedSessionsKey = useMemo(() => recapSessionsKey(scopedSessions), [scopedSessions]);
  const selectedSessionKey = selectedSession ? recapSessionsKey([selectedSession]) : null;
  const selectedLedgerId = selectedLedger?.id ?? null;
  const choice = recapChoiceKey({ scope, selectedKey, reviewedAt: checkpoint?.reviewedAt, retry });
  const recapInputs = useRef({ scopedSessions, selectedSession, selectedLedger, choice });
  recapInputs.current = { scopedSessions, selectedSession, selectedLedger, choice };
  const shownChoice = useRef<string | null>(null);
  const waitingForCheckpoint = recapWaitsForReviewMark(scope, checkpointLoaded);

  useEffect(() => {
    if (waitingForCheckpoint) {
      setLoading(true);
      return;
    }
    const { scopedSessions, selectedSession, selectedLedger, choice } = recapInputs.current;
    let current = true;
    setLoading(true);
    setError(null);
    if (shownChoice.current !== choice) setChangeSet(null);
    const request = selectedKey === "combined"
      ? api.projectRecap(projectId, scopedSessions.map((session) => session.path))
      : selectedKey === "git"
        ? api.projectGitChangeSet(projectId)
        : selectedSession
          ? api.projectSessionChangeSet(projectId, selectedSession.path)
          : selectedLedger
            ? Promise.resolve(selectedLedger.changeSet)
            : api.projectRecap(projectId, scopedSessions.map((session) => session.path));
    void request
      .then((result) => {
        if (!current) return;
        shownChoice.current = choice;
        setChangeSet(result);
      })
      .catch((reason: unknown) => {
        if (!current) return;
        setChangeSet(null);
        setError(String(reason));
      })
      .finally(() => {
        if (current) setLoading(false);
      });
    return () => {
      current = false;
    };
  }, [projectId, retry, scope, scopedSessionsKey, selectedKey, selectedLedgerId, selectedSessionKey, waitingForCheckpoint]);

  async function markReviewed(where: "header" | "footer") {
    clearRecapConversationRequest();
    setMarkingReviewed(true);
    setReviewError(null);
    setReviewStatus(null);
    try {
      const next = await api.markProjectReviewed(projectId);
      window.dispatchEvent(new CustomEvent(REVIEW_CHECKPOINT_SAVED, { detail: next }));
      setScopeState("since");
      setSelectedKeyState("combined");
      setReviewStatus(reviewCheckpointSavedMessage(next.reviewedAt));
      setMarkedThisVisit(true);
      setReviewedPulse({ nonce: Date.now(), where });
      setRetry((value) => value + 1);
    } catch (reason) {
      setReviewError({ message: String(reason), where });
    } finally {
      setMarkingReviewed(false);
    }
  }

  async function exportReviewReceipt() {
    setReceiptStatus(null);
    setExportingReceipt(true);
    setError(null);
    try {
      const path = await api.pickReviewReceiptPath();
      if (!path) return;
      const result = await api.projectReviewReceiptExport(
        projectId,
        scopedSessions.map((session) => session.path),
        scope,
        path
      );
      setReceiptStatus(`Summary saved (${Math.max(1, Math.ceil(result.bytesWritten / 1024))} KB). It holds counts and limits only: no project name, paths, file names, prompts, conversations or code.`);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setExportingReceipt(false);
    }
  }

  const selectedTitle = selectedKey === "combined"
    ? scope === "since" ? "New changes since your last review" : "Everything Code Hangar found"
    : selectedKey === "git" ? "File changes Git can see now"
      : selectedSession?.displayName ?? selectedLedger?.changeSet.sourceKind ?? "Saved review";
  const selectedSource = selectedKey === "combined" ? "All sources together"
    : selectedKey === "git" ? "Project files, checked with Git"
      : selectedSession ? `AI conversation from ${sourceLabel(selectedSession)}` : "Saved from an earlier review";
  const nextItemNewCount = nextItem ? nextItem.unreviewedCount + nextItem.unknownTimestampCount : 0;
  const nothingToShowYet = loading && !changeSet;
  const checkingAgain = loading && changeSet !== null;

  return (
    <div className="project-home recap-home">
      <div className="project-home-intro recap-intro">
        <div className="recap-intro-heading">
          <div>
            <span>What changed</span>
            <h2>See what your AI tools changed, in plain language</h2>
          </div>
          <ConceptHelp concept="whatChanged" />
        </div>
        <p>Pick <Term help={TERM_HELP.git}>Git</Term> or an AI conversation to see where a change came from. Opening one only reads it.</p>
        {DetailLayer ? <div className="recap-ai-available"><Sparkles size={15} /><span>Explain these changes with AI sits just above the files, for whatever you pick.</span></div> : null}
        <div className="recap-readonly-note"><ShieldCheck size={15} /><span><strong>Read-only.</strong> Nothing here can commit, push, change a branch or edit a file.</span></div>
        <div className="recap-scope-bar">
          <div className="recap-scope-tabs" role="tablist" aria-label="Which changes to show">
            <button type="button" role="tab" aria-selected={scope === "since"} className={scope === "since" ? "active" : ""} onClick={() => { setScope("since"); setSelectedKey("combined"); }} data-help="Show only the AI work newer than your last Mark as reviewed.">New since you last reviewed</button>
            <button type="button" role="tab" aria-selected={scope === "all"} className={scope === "all" ? "active" : ""} onClick={() => { setScope("all"); setSelectedKey("combined"); }} data-help="Show every change Code Hangar found for this project, reviewed or not.">Everything found</button>
          </div>
          <div className="recap-scope-actions">
            <button type="button" className="secondary-button compact" disabled={exportingReceipt} onClick={() => void exportReviewReceipt()} data-help="Save an HTML file with counts only, to share. It leaves out the project name, paths, file names, prompts, conversations and code.">
              <Download size={14} /> {exportingReceipt ? "Saving…" : "Save a summary to share"}
            </button>
            <button type="button" className="secondary-button compact" disabled={markingReviewed || checkingAgain} onClick={() => void markReviewed("header")} data-help="Remember that you’ve looked at these changes, so next time “New since you last reviewed” starts here. It doesn’t approve code or change files.">
              <CheckCircle2 size={14} /> {markingReviewed ? "Saving…" : "Mark as reviewed"}
            </button>
            {reviewedPulse?.where === "header" ? <SuccessPulse key={reviewedPulse.nonce} label="Reviewed" /> : null}
            <ConceptHelp concept="reviewPoint" />
          </div>
        </div>
        {/* Just marked: the saved message below says the same date, so this line steps aside. */}
        {reviewStatus ? null : <small className="recap-checkpoint">
          {checkpoint
            ? <>You last <Term help={TERM_HELP.markedReviewed}>marked this project as reviewed</Term> on {new Date(checkpoint.reviewedAt).toLocaleString()}.</>
            : <>You haven’t <Term help={TERM_HELP.markedReviewed}>marked this project as reviewed</Term> yet, so “New since you last reviewed” shows everything found.</>}
        </small>}
        {reviewStatus ? <small className="recap-receipt-status" role="status" aria-live="polite">{reviewStatus}</small> : null}
        {reviewError?.where === "header" ? <small className="recap-review-error" role="alert">{markReviewedErrorText(reviewError.message)}</small> : null}
        {receiptStatus ? <small className="recap-receipt-status" role="status">{receiptStatus}</small> : null}
        {ledgerWarning ? (
          <div className="recap-ledger-warning" role="status">
            <AlertTriangle size={15} />
            <span><strong>Some earlier reviews are hidden.</strong> {ledgerWarning}</span>
          </div>
        ) : null}
      </div>
      <div className="recap-layout">
        <aside className="recap-session-list" aria-label="Choose which changes to look at">
          <div className="recap-list-heading">
            <span className="recap-list-title"><strong>Choose a source</strong><small>{scopedSessions.length} AI conversation{scopedSessions.length === 1 ? "" : "s"}</small></span>
            <ConceptHelp concept="evidence" />
          </div>
          <section className="recap-source-section">
            <div className="recap-source-section-heading"><span>Overview</span></div>
            <button type="button" className={selectedKey === "combined" ? "active" : ""} onClick={() => setSelectedKey("combined")} data-help="Show every change from every source together. The best place to start.">
              <FileDiff size={15} />
              <span><strong>{scope === "since" ? "All new changes together" : "All changes together"}</strong><small>Best place to start</small></span>
            </button>
          </section>

          <section className="recap-source-section">
            <div className="recap-source-section-heading"><span>Project files now</span><ConceptHelp concept="git" /></div>
            <button type="button" className={selectedKey === "git" ? "active" : ""} onClick={() => setSelectedKey("git")} data-help="Show the changes Git can see in this project’s files right now. No Git command changes anything.">
              <GitBranch size={15} />
              <span><strong>Changes Git can see</strong><small>Saved and unsaved changes on this PC</small></span>
            </button>
          </section>

          <section className="recap-source-section recap-conversation-sources">
            <div className="recap-source-section-heading"><span>AI conversations</span><ConceptHelp concept="aiConversations" /></div>
            {sessionGroups.length === 0 ? <small className="recap-source-empty">No AI conversations in this time range.</small> : null}
            {sessionGroups.map((group, groupIndex) => (
              <RecapSessionGroup
                key={group.label}
                label={group.label}
                items={group.items}
                defaultOpen={groupIndex === 0 || group.items.some((session) => selectedKey === `session:${sessionKey(session)}`)}
                selectedKey={selectedKey}
                onSelect={setSelectedKey}
                onContextMenu={onSessionContextMenu}
              />
            ))}
          </section>

          {retainedLedger.length > 0 ? (
            <section className="recap-source-section recap-retained-sources">
              <div className="recap-source-section-heading"><span>Saved from earlier reviews</span><ConceptHelp concept="reviewPoint" /></div>
              {retainedLedger.map((entry) => (
                <button type="button" className={selectedKey === `ledger:${entry.id}` ? "active" : ""} key={`ledger:${entry.id}`} onClick={() => setSelectedKey(`ledger:${entry.id}`)} data-help="Show changes you saved when you marked an earlier review. They stay even after the conversation is gone.">
                  <History size={15} />
                  <span><strong>Saved on {new Date(entry.observedAt).toLocaleDateString()}</strong><small>{entry.changeSet.files.length} file{entry.changeSet.files.length === 1 ? "" : "s"}</small></span>
                </button>
              ))}
            </section>
          ) : null}
        </aside>
        <section className="recap-detail" aria-live="polite">
          <header className="recap-detail-heading">
            <div>
              <span>{selectedSource}</span>
              <h3>{selectedTitle}</h3>
            </div>
            <div className="recap-detail-actions">
              <ConceptHelp concept={selectedKey === "git" ? "git" : selectedSession ? "aiConversations" : "evidence"} />
              {selectedSession ? <button type="button" className="secondary-button compact" onClick={() => onOpenSession(selectedSession)} data-help="Read the whole conversation. Opening it only reads it, and secrets are hidden.">
                <MessageSquare size={14} /> Open conversation
              </button> : null}
            </div>
          </header>
          {checkingAgain ? (
            <div className="recap-coverage" role="status">
              <RefreshCcw className="spin" size={17} />
              <div>
                <strong>{RECAP_CHECKING_AGAIN.title}</strong>
                <span>{RECAP_CHECKING_AGAIN.note}</span>
              </div>
            </div>
          ) : null}
          {nothingToShowYet ? (
            <div className="recap-state">
              <RefreshCcw className="spin" size={20} />
              <strong>Loading the changes…</strong>
              {selectedKey === "combined" && scopedSessions.length > 1 ? (
                <small>Reading {Math.min(scopedSessions.length, 30).toLocaleString()} conversations and the Git history. Nothing here changes any file.</small>
              ) : null}
            </div>
          ) : error ? (
            <div className="recap-state error" role="alert">
              <AlertTriangle size={20} />
              <div><strong>{recapLoadErrorTitle(selectedKey)}</strong><span>{error}</span></div>
              <button type="button" className="secondary-button compact" onClick={() => setRetry((value) => value + 1)} data-help="Load these changes again. Nothing is run or changed.">Try again</button>
            </div>
          ) : changeSet ? (
            DetailLayer && (selectedKey === "combined" || selectedKey === "git" || selectedSession)
              ? <Suspense fallback={<div className="recap-state"><RefreshCcw className="spin" size={20} /><strong>Preparing AI explanation tools</strong></div>}>
                  <DetailLayer
                    key={`${projectId}:${selectedKey}:${scope}`}
                    projectId={projectId}
                    sessionPaths={detailSessionPaths}
                    sourceMode={detailSourceMode}
                    changeSet={changeSet}
                    checkingAgain={checkingAgain}
                    aiPanelOpen={aiPanelOpen}
                    onAiPanelOpenChange={setAiPanelOpen}
                  />
                </Suspense>
              : <RecapChangeSet changeSet={changeSet} savedReview={Boolean(selectedLedger)} />
          ) : null}
          {nothingToShowYet ? null : <ScanSeenChanges projectId={projectId} shownWith={changeSet} />}
          {nothingToShowYet ? null : (
            <footer className="recap-review-footer" aria-label="After reading">
              <div>
                <strong>{markedThisVisit ? "Marked as reviewed" : "Done reading?"}{reviewedPulse?.where === "footer" ? <SuccessPulse key={reviewedPulse.nonce} label="Reviewed" /> : null}</strong>
                <span>{markedThisVisit
                  ? reviewedFooterText
                  : "Mark this project as reviewed, so next time only newer AI work shows up."}</span>
                {reviewError?.where === "footer" ? <small className="recap-review-error" role="alert">{markReviewedErrorText(reviewError.message)}</small> : null}
              </div>
              {!markedThisVisit ? (
                <button type="button" className="action-button compact" disabled={markingReviewed || checkingAgain} onClick={() => void markReviewed("footer")} data-help="Remember that you’ve looked at these changes, so next time “New since you last reviewed” starts here. It doesn’t approve code or change files.">
                  <CheckCircle2 size={14} /> {markingReviewed ? "Saving…" : "Mark as reviewed"}
                </button>
              ) : null}
              {nextItem && flow.openProjectRecap ? (
                <button type="button" className={markedThisVisit ? "action-button compact" : "secondary-button compact"} onClick={() => flow.openProjectRecap?.(nextItem.project.id)} data-help={`Open What changed for ${nextItem.project.name}, the next project with AI work you haven’t reviewed.`}>
                  Next: {nextItem.project.name} ({nextItemNewCount} new) <ArrowRight size={14} />
                </button>
              ) : null}
            </footer>
          )}
        </section>
      </div>
    </div>
  );
});

const RECAP_FILE_PAGE_SIZE = 20;

export function nextRecapFileLimit(current: number, total: number) {
  return Math.min(total, Math.max(RECAP_FILE_PAGE_SIZE, current + RECAP_FILE_PAGE_SIZE));
}

const SCAN_SEEN_LISTED = 10;

function scanSeenKindLabel(kind: string) {
  if (kind === "created") return "Added";
  if (kind === "removed") return "Deleted";
  if (kind === "modified") return "Edited";
  return kind;
}

/**
 * Files the inventory scan observed changing, with no record of what changed them.
 *
 * This page combines three sources that each carry provenance: an edit made in
 * Code Hangar, a Git record, an AI conversation. A file that simply appeared in
 * the folder carries none of them, and `docs/ui_principles.md` forbids inventing
 * one — background freshness must never "claim that a correlated app caused an
 * observed file change", and inferred relationships must not be overstated.
 *
 * Leaving them out entirely would mislead in the other direction. On a project
 * with no Git and no linked conversation, seven new files could land and this
 * page would say "2 recorded changes across 1 file" and look complete.
 * Understating what happened misleads as surely as overstating who did it.
 *
 * So they are shown, counted and named as unexplained, in their own block, after
 * the explained ones and visibly apart from them.
 */
function ScanSeenChanges({ projectId, shownWith }: { projectId: number; shownWith: SessionChangeSet | null }) {
  const [events, setEvents] = useState<FileChangeEvent[] | null>(null);

  // Asked again with each new answer above it, and what was seen before stays until then.
  useEffect(() => {
    let live = true;
    void api.recentFileChanges(projectId, 60).then(
      (rows) => {
        if (live) setEvents(rows);
      },
      () => {
        // A missing timeline is not an error worth interrupting the recap for:
        // this block is additional context, never the reason the page exists.
        if (live) setEvents([]);
      }
    );
    return () => {
      live = false;
    };
  }, [projectId, shownWith]);

  const counts = useMemo(() => {
    const totals = { created: 0, modified: 0, removed: 0, other: 0 };
    for (const event of events ?? []) {
      if (event.changeKind === "created") totals.created += 1;
      else if (event.changeKind === "modified") totals.modified += 1;
      else if (event.changeKind === "removed") totals.removed += 1;
      else totals.other += 1;
    }
    return totals;
  }, [events]);

  if (!events || events.length === 0) return null;
  const parts = [
    counts.created > 0 ? `${counts.created} added` : "",
    counts.modified > 0 ? `${counts.modified} edited` : "",
    counts.removed > 0 ? `${counts.removed} deleted` : ""
  ].filter(Boolean);

  return (
    <div className="recap-coverage">
      <FileDiff size={17} />
      <div>
        <strong>
          {events.length} file{events.length === 1 ? "" : "s"} changed, with no recorded cause
        </strong>
        <span>
          {parts.join(" · ")}
          {parts.length > 0 ? ". " : ""}
          Code Hangar noticed these while scanning. Nothing above explains them: no edit made here,
          no Git record, no conversation. It will not guess which app was responsible.
        </span>
        <details className="recap-technical-note">
          <summary data-help="List the files the scans saw change in this project, without naming any app.">
            Show what the scan saw
          </summary>
          {events.slice(0, SCAN_SEEN_LISTED).map((event) => (
            <p key={`${event.id}`}>
              <strong>{scanSeenKindLabel(event.changeKind)}:</strong> {event.displayName}
              {event.path && event.path !== event.displayName ? ` · ${event.path}` : ""}
            </p>
          ))}
          {events.length > SCAN_SEEN_LISTED ? (
            <p>
              {events.length - SCAN_SEEN_LISTED} more are listed under Recent file changes on Overview.
            </p>
          ) : null}
        </details>
      </div>
    </div>
  );
}

/**
 * Where the sources card sits. Only "All sources read" (level "full") is an all-clear
 * that waits below the files. Every other state says something couldn't be read, or
 * may not have been ("Some sources couldn't be read" for partial, direct edits only
 * or an unknown level; "No changes found in the sources" for none, which also covers
 * sources that couldn't be opened), so it stays at the top, above the files, as
 * prominent as before.
 */
export function recapCoverageAtTop(level: string, savedReview = false) {
  // A saved review was not read now, whatever level it had when it was saved.
  return savedReview || level !== "full";
}

/**
 * The sources card for one entry under "Saved from earlier reviews". Nothing was read
 * now: the combined view counts the same evidence as "saved from an earlier review and
 * not checked again" (project_review.rs coverage), and this says the same in this view.
 */
export const SAVED_REVIEW_COVERAGE = {
  title: "Saved from an earlier review",
  note: "These changes were saved from an earlier review and not checked again now, so the files may have changed since. Use it as a guide, not a full history."
} as const;

/** Added to the saved card when the review itself was incomplete when it was saved. */
export const SAVED_REVIEW_INCOMPLETE = " Some sources couldn’t be read when it was saved.";

export function RecapChangeSet({ changeSet, renderEditAction, aiPanel, savedReview = false }: {
  changeSet: SessionChangeSet;
  renderEditAction?: (filePath: string, editIndex: number) => ReactNode;
  /** Explain these changes with AI (AI Connector): one row just above the files. */
  aiPanel?: ReactNode;
  /** True for an entry under "Saved from earlier reviews": shown as saved, not read now. */
  savedReview?: boolean;
}) {
  const [fileLimit, setFileLimit] = useState(RECAP_FILE_PAGE_SIZE);
  useEffect(() => setFileLimit(RECAP_FILE_PAGE_SIZE), [changeSet]);
  const visibleFiles = changeSet.files.slice(0, fileLimit);
  const coverage = savedReview ? SAVED_REVIEW_COVERAGE : coverageCopy(changeSet.coverage.level, changeSet.editCount);
  const coverageIcon = savedReview
    ? <History size={17} />
    : changeSet.coverage.level === "full"
      ? <CheckCircle2 size={17} />
      : changeSet.coverage.level === "none"
        ? <AlertTriangle size={17} />
        : <ShieldCheck size={17} />;
  const coverageCard = (
    <div className={`recap-coverage coverage-${savedReview ? "saved" : changeSet.coverage.level}`}>
      {coverageIcon}
      <div>
        <strong><Term help={TERM_HELP.sources}>{coverage.title}</Term></strong>
        {/* A review saved while something couldn't be read says so here, not only in the closed note. */}
        <span>{coverage.note}{savedReview && changeSet.coverage.level !== "full" ? SAVED_REVIEW_INCOMPLETE : ""}</span>
        <details className="recap-technical-note">
          <summary data-help="Show which sources Code Hangar read for this view, and their limits.">How Code Hangar worked this out</summary>
          <p>{savedReview ? `When it was saved: ${coverageLabelSentence(changeSet.coverage.label)}` : coverageLabelSentence(changeSet.coverage.label)}</p>
          <p>{changeSet.coverage.note}</p>
        </details>
      </div>
    </div>
  );
  const coverageAtTop = recapCoverageAtTop(changeSet.coverage.level, savedReview);
  // The change comes first: the counts, then the files and their exact lines. The
  // explanations follow the files, except a warning that something couldn't be read,
  // which stays above them.
  return (
    <>
      {coverageAtTop ? coverageCard : null}
      <div className="recap-metrics" aria-label="Totals of the recorded changes">
        <span><strong>{changeSet.files.length}</strong> file{changeSet.files.length === 1 ? "" : "s"} changed</span>
        <span><strong>{changeSet.editCount}</strong> change{changeSet.editCount === 1 ? "" : "s"}</span>
        {/* A count, not a signed number: "1 line removed", never "-1 lines removed". */}
        <span className="added"><strong>{lineCount(changeSet.addedLines)}</strong> {lineWord(changeSet.addedLines)} added</span>
        <span className="removed"><strong>{lineCount(changeSet.removedLines)}</strong> {lineWord(changeSet.removedLines)} removed</span>
        <ConceptHelp concept="lineChanges" />
      </div>
      {changeSet.redactedCount > 0 || changeSet.omittedRecords > 0 ? (
        <p className="recap-bounds">
          {changeSet.redactedCount > 0 ? `${changeSet.redactedCount} possible secret${changeSet.redactedCount === 1 ? "" : "s"} hidden.` : ""}
          {changeSet.omittedRecords > 0 ? ` ${changeSet.omittedRecords} unreadable or very large ${changeSet.omittedRecords === 1 ? "entry was" : "entries were"} left out.` : ""}
        </p>
      ) : null}
      {aiPanel}
      {changeSet.files.length === 0 ? (
        <div className="recap-no-changes">
          <FileDiff size={22} />
          <strong>No file edits were recorded</strong>
          <span>The conversation is still there. This means “not proven”, not “nothing changed”.</span>
        </div>
      ) : (
        <div className="recap-files-block">
          <div className="recap-files-heading">
            <div><strong>Files and exact lines</strong><span>Open a file to see each request, where it came from and the full line-by-line comparison.</span></div>
            <ConceptHelp concept="lineChanges" />
          </div>
          <div className="recap-files">
          {visibleFiles.map((file, fileIndex) => (
            <RecapFileDetails
              key={`${file.path}:${file.edits.length}:${file.addedLines}:${file.removedLines}`}
              file={file}
              initiallyOpen={fileIndex === 0}
              renderEditAction={renderEditAction}
            />
          ))}
          </div>
          {visibleFiles.length < changeSet.files.length ? (
            <div className="progressive-list-controls recap-file-controls" aria-label={`Showing ${visibleFiles.length} of ${changeSet.files.length} changed files`}>
              <span>Showing {visibleFiles.length} of {changeSet.files.length} files</span>
              <button type="button" className="secondary-button compact" onClick={() => setFileLimit((current) => nextRecapFileLimit(current, changeSet.files.length))} data-help={`Show the next ${RECAP_FILE_PAGE_SIZE} changed files.`}>Load more</button>
              <button type="button" className="secondary-button compact" onClick={() => setFileLimit(changeSet.files.length)} data-help="List every changed file. Each one still opens only when you click it.">Show all files</button>
            </div>
          ) : null}
        </div>
      )}
      <div className="recap-plain-summary">
        <div>
          <strong>What this means</strong>
          <p>Code Hangar found {changeSet.editCount} recorded change{changeSet.editCount === 1 ? "" : "s"} in {changeSet.files.length} file{changeSet.files.length === 1 ? "" : "s"}.{changeSet.files.length > 0 ? " Open a file above to see the request and the exact lines." : ""}</p>
        </div>
        <ConceptHelp concept="evidence" />
      </div>
      {coverageAtTop ? null : coverageCard}
    </>
  );
}

function RecapFileDetails({
  file,
  initiallyOpen,
  renderEditAction
}: {
  file: SessionChangeSet["files"][number];
  initiallyOpen: boolean;
  renderEditAction?: (filePath: string, editIndex: number) => ReactNode;
}) {
  const [open, setOpen] = useState(initiallyOpen);
  return (
    <details open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary data-help={`Show or hide the recorded edits to ${file.path}, with the lines added and removed.`}>
        <FileDiff size={15} />
        <code>{file.path}</code>
        {file.reality ? <span className={`recap-reality ${file.reality.status}`} title={realityTitle(file.reality)}>{friendlyRealityLabel(file.reality.status, file.reality.label)}</span> : null}
        <span className="recap-file-counts"><b>+{file.addedLines}</b> <i>-{file.removedLines}</i></span>
      </summary>
      {open ? (
        <div className="recap-file-edits">
          {file.edits.map((edit, editIndex) => (
            <section className="recap-edit" key={`${edit.source}-${editIndex}`}>
              <div className="recap-edit-heading">
                <div>
                  <strong>{friendlyEditSummary(edit.summary)}</strong>
                  <span>{friendlyEditSource(edit.source)}</span>
                  {edit.provenance || edit.confidence ? <small>{friendlyConfidence(edit.confidence, edit.source) ?? (editOrigin(edit.source) === "git" ? "Read from Git on this PC" : editOrigin(edit.source) === "code-hangar" ? "Read from Code Hangar's own record of the edit" : "Read from what your AI tool saved")}</small> : null}
                  <details className="recap-technical-source">
                    <summary data-help="Show the raw record behind this change, as your AI tool saved it.">Show technical source</summary>
                    <code>{edit.source}</code>
                    {edit.provenance ? <span>{edit.provenance}</span> : null}
                    {edit.confidence ? <span>Source status: {edit.confidence}</span> : null}
                  </details>
                </div>
                <div className="recap-edit-metrics">
                  {renderEditAction?.(file.path, editIndex)}
                  {edit.reality ? <span className={`recap-reality ${edit.reality.status}`} title={realityTitle(edit.reality)}>{friendlyRealityLabel(edit.reality.status, edit.reality.label)}</span> : null}
                  <span>{edit.addedLines} added / {edit.removedLines} removed</span>
                </div>
              </div>
              {edit.request ? <blockquote><span>You asked</span><ExpandableText text={edit.request} threshold={220} expandLabel="Show the full request" /></blockquote> : null}
              {edit.hunks.map((hunk, hunkIndex) => (
                <div className="recap-hunk" key={`${hunk.header}-${hunkIndex}`}>
                  <div className="recap-hunk-header">{hunk.header}</div>
                  <pre>{hunk.lines.map((line, lineIndex) => (
                    <span className={`recap-diff-line ${line.kind}`} key={`${lineIndex}-${line.content}`}>
                      <b>{lineNumber(line)}</b>
                      <i>{line.kind === "added" ? "+" : line.kind === "removed" ? "-" : " "}</i>
                      <code>{line.content || " "}</code>
                    </span>
                  ))}</pre>
                </div>
              ))}
            </section>
          ))}
        </div>
      ) : null}
    </details>
  );
}
