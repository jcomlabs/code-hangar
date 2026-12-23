import { Fragment, lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import { ArrowLeft, ChevronDown, ChevronLeft, ChevronRight, Copy, Eye, FolderOpen, History, Info, Layers, Loader2, Lock, MessageSquare, Search, X } from "lucide-react";
import { searchTerms, textHasEvery } from "../documentSearch";
import { BackendMessageDetails } from "../BackendMessageDetails";
import { clampSessionTranscriptPage, compactSessionToolActivity, initialSessionTranscriptPage, parseSessionMetadata, parseSessionTranscript, SESSION_TRANSCRIPT_PAGE_SIZE, sessionPartShown, sessionSupportsProgressiveLoading, sessionTranscriptPageCount, sessionTranscriptPageSlice, type SessionMetadataSummary } from "../session-transcript";
import { conversationKindText, sessionAssociationHelpText, sessionAssociationLabelText, type SessionPreviewLoadKind } from "../sessionAssociation";
import type { ProjectSummary, SessionDiscoveryCandidate, SessionPreview } from "../types";
import { SectionTitle, formatBytes, formatTimestamp } from "../ui";

// The open conversation and its Details pane. Loaded only when a conversation is
// opened, so the first screen doesn't carry it.
const SessionTurnBody = lazy(() => import("./SessionTurnBody").then((module) => ({ default: module.SessionTurnBody })));

export function SessionCenterView({
  session,
  preview,
  loading,
  loadKind,
  error,
  onLoadMore,
  onLoadFull,
  onBack,
  backLabel,
  onOpenChanges,
  findWords = null,
  onCloseFind
}: {
  session: SessionDiscoveryCandidate;
  preview: SessionPreview | null;
  loading: boolean;
  loadKind: SessionPreviewLoadKind | null;
  error: string | null;
  onLoadMore: () => void;
  onLoadFull: () => void;
  onBack: () => void;
  /** The session's own project name, or null when it has no registered project. */
  backLabel: string | null;
  /** Opens What changed of the linked project with this conversation selected. */
  onOpenChanges?: () => void;
  /** Opened from Search inside files: the words to find, jump to and highlight. */
  findWords?: string | null;
  onCloseFind?: () => void;
}) {
  const [mode, setMode] = useState<"rendered" | "source">("rendered");
  const [transcriptPage, setTranscriptPage] = useState(0);
  const transcriptRef = useRef<HTMLDivElement>(null);
  const readableText = preview?.renderedText ?? preview?.text ?? "";
  const turns = useMemo(() => (preview ? parseSessionTranscript(readableText) : []), [preview, readableText]);
  const displayTurns = useMemo(() => compactSessionToolActivity(turns), [turns]);
  const metadata = useMemo(() => (preview ? parseSessionMetadata(preview.text) : null), [preview]);
  const transcriptPageCount = sessionTranscriptPageCount(displayTurns.length);
  const safeTranscriptPage = clampSessionTranscriptPage(transcriptPage, displayTurns.length);
  const pagedTurns = useMemo(
    () => sessionTranscriptPageSlice(displayTurns, safeTranscriptPage),
    [displayTurns, safeTranscriptPage]
  );
  const transcriptIsPaged = displayTurns.length > SESSION_TRANSCRIPT_PAGE_SIZE;
  const transcriptRangeStart = safeTranscriptPage * SESSION_TRANSCRIPT_PAGE_SIZE + 1;
  const transcriptRangeEnd = Math.min(displayTurns.length, transcriptRangeStart + pagedTurns.length - 1);

  useEffect(() => {
    setTranscriptPage(initialSessionTranscriptPage(displayTurns.length, Boolean(preview?.truncated)));
  }, [displayTurns.length, preview?.previewLimitBytes, preview?.truncated, session.path]);

  useEffect(() => {
    transcriptRef.current?.scrollTo({ top: 0 });
  }, [safeTranscriptPage, session.path]);

  const selectTranscriptPage = (nextPage: number) => {
    setTranscriptPage(clampSessionTranscriptPage(nextPage, displayTurns.length));
  };

  // Find in this conversation: opened with the search's words, edited here; Enter goes
  // to the next message that holds them, Shift+Enter to the previous one.
  const [findQuery, setFindQuery] = useState(findWords ?? "");
  const [findIndex, setFindIndex] = useState(0);
  useEffect(() => {
    setFindQuery(findWords ?? "");
    setFindIndex(0);
  }, [findWords, session.path]);
  const findTerms = useMemo(() => (findWords !== null ? searchTerms(findQuery) : []), [findQuery, findWords]);
  const findMatches = useMemo(
    () => (findTerms.length > 0 ? displayTurns.flatMap((turn, index) => (textHasEvery(turn.content, findTerms) ? [index] : [])) : []),
    [displayTurns, findTerms]
  );
  const activeFindTurn = findMatches.length > 0 ? findMatches[Math.min(findIndex, findMatches.length - 1)] : null;
  // Runs after the paging effects above, so the page that holds the match wins.
  useEffect(() => {
    if (activeFindTurn === null) return;
    setTranscriptPage(Math.floor(activeFindTurn / SESSION_TRANSCRIPT_PAGE_SIZE));
  }, [activeFindTurn, displayTurns.length, preview?.previewLimitBytes]);
  useEffect(() => {
    if (activeFindTurn === null) return;
    transcriptRef.current?.querySelector(".session-turn.find-hit")?.scrollIntoView({ block: "center" });
  }, [activeFindTurn, safeTranscriptPage]);
  const stepFind = (step: number) => {
    if (findMatches.length === 0) return;
    setFindIndex((current) => (Math.min(current, findMatches.length - 1) + step + findMatches.length) % findMatches.length);
  };

  return (
    <div className="session-open">
      <button
        type="button"
        className="tool-back-button"
        onClick={onBack}
        data-help={backLabel ? `Go back to the screen that opened this conversation, or to ${backLabel} if there is none.` : "Go back to the previous screen."}
      >
        <ArrowLeft size={15} />
        {backLabel ? `Back to ${backLabel}` : "Back"}
      </button>
      <header className="session-open-header">
        <MessageSquare size={16} />
        <div className="session-open-heading">
          <strong>{metadata?.title ?? session.displayName}</strong>
          <span
            className="session-open-breadcrumb"
            title={session.path}
            data-help="The full path of this conversation file, and a button to copy it, are in the Details pane."
          >
            {conversationKindText(session)}{session.modifiedMs != null ? ` · ${formatTimestamp(session.modifiedMs)}` : ""}
          </span>
        </div>
        {onOpenChanges ? (
          <button type="button" className="secondary-button compact" onClick={onOpenChanges} data-help="Open What changed for this project with this conversation selected: the files it edited and the exact lines. Nothing is run.">
            <History size={14} /> See what this conversation changed
          </button>
        ) : null}
        {preview ? (
          <div className="session-view-toggle">
            <button className={`segmented ${mode === "rendered" ? "active" : ""}`} type="button" aria-pressed={mode === "rendered"} onClick={() => setMode("rendered")} data-help="Show the conversation in a readable, turn-by-turn layout.">
              Rendered
            </button>
            <button className={`segmented ${mode === "source" ? "active" : ""}`} type="button" aria-pressed={mode === "source"} onClick={() => setMode("source")} data-help="Show the raw text of the conversation file, exactly as your AI tool saved it.">
              Source
            </button>
          </div>
        ) : null}
      </header>
      <div className="session-open-content">
        {sessionSupportsProgressiveLoading(session.association, preview) && preview ? (
          <div className="session-load-controls" role="status" aria-live="polite">
            <div className="session-load-copy">
              <strong>Showing the {sessionPartShown(preview.path)} {formatBytes(preview.previewLimitBytes)} of {formatBytes(preview.sizeBytes)}</strong>
              <span>Big conversations open in parts, so they load quickly.</span>
            </div>
            <div className="session-load-actions">
              <button
                className="secondary-button"
                type="button"
                disabled={loading}
                onClick={onLoadMore}
                data-help="Load more of the conversation. What you’re reading stays on screen."
              >
                {loading && loadKind === "more" ? <Loader2 className="spin" size={14} /> : <ChevronDown size={14} />}
                {loading && loadKind === "more" ? "Loading more…" : "Load more"}
              </button>
              <button
                className="secondary-button"
                type="button"
                disabled={loading}
                onClick={onLoadFull}
                data-help={`Read the whole conversation (${formatBytes(preview.sizeBytes)}) now. This is the only button that reads the full file.`}
              >
                {loading && loadKind === "full" ? <Loader2 className="spin" size={14} /> : <Layers size={14} />}
                {loading && loadKind === "full" ? "Loading everything…" : "Load everything"}
              </button>
            </div>
          </div>
        ) : null}
        {loading && !preview ? (
          <div className="session-loading-state" role="status" aria-live="polite">
            <p>{findWords ? "Loading the conversation up to the words…" : "Loading the conversation…"}</p>
            <div className="session-loading-turns" aria-hidden="true">
              {Array.from({ length: 4 }).map((_, index) => (
                <div className="session-loading-turn" key={index}>
                  <span className="skeleton skeleton-line session-loading-role" />
                  <span className="skeleton skeleton-line session-loading-copy" />
                  <span className="skeleton skeleton-line session-loading-copy short" />
                </div>
              ))}
            </div>
          </div>
        ) : null}
        {error ? <BackendMessageDetails className="scan-error" message={error} context={{ action: "open this conversation" }} /> : null}
        {preview && mode === "source" ? <pre className="session-preview-text">{preview.text}</pre> : null}
        {findWords !== null && preview && mode === "rendered" ? (
          <div className="session-find-bar" role="search" aria-label="Find in this conversation">
            <Search size={14} aria-hidden="true" />
            <input
              type="search"
              value={findQuery}
              aria-label="Words to find in this conversation"
              data-help="The words from Search inside files. Enter goes to the next message that holds them, Shift+Enter to the previous one."
              onChange={(event) => { setFindQuery(event.target.value); setFindIndex(0); }}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  stepFind(event.shiftKey ? -1 : 1);
                }
              }}
            />
            <span className="session-find-count" role="status">
              {findMatches.length > 0
                ? `${(Math.min(findIndex, findMatches.length - 1) + 1).toLocaleString()} of ${findMatches.length.toLocaleString()}${preview.truncated ? " so far" : ""}`
                : preview.truncated ? "Not in the part loaded yet" : "Not in the messages shown. It may be in tool activity: see Source."}
            </span>
            <button type="button" className="secondary-button compact" disabled={findMatches.length < 2} onClick={() => stepFind(-1)} data-help="Go to the previous message that holds the words (Shift+Enter).">Previous</button>
            <button type="button" className="secondary-button compact" disabled={findMatches.length < 2} onClick={() => stepFind(1)} data-help="Go to the next message that holds the words (Enter).">Next</button>
            {findMatches.length === 0 && preview.truncated ? (
              <button type="button" className="secondary-button compact" disabled={loading} onClick={onLoadFull} data-help="Read the whole conversation to look for the words in all of it.">Load everything</button>
            ) : null}
            {onCloseFind ? <button type="button" className="icon-button" aria-label="Close find" onClick={onCloseFind} data-help="Close the search. The conversation stays open."><X size={14} /></button> : null}
          </div>
        ) : null}
        {preview && mode === "rendered" && transcriptIsPaged ? (
          <nav className="session-page-controls" aria-label="Conversation pages">
            <div className="session-page-summary">
              <strong>{!preview.truncated && preview.sourceTruncated ? "Whole conversation" : "Loaded so far"}</strong>
              <span>Messages {transcriptRangeStart.toLocaleString()}–{transcriptRangeEnd.toLocaleString()} of {displayTurns.length.toLocaleString()}</span>
            </div>
            <div className="session-page-actions">
              <button
                type="button"
                aria-label="Previous page"
                disabled={safeTranscriptPage === 0}
                onClick={() => selectTranscriptPage(safeTranscriptPage - 1)}
                data-help="Show the previous page of the conversation."
              >
                <ChevronLeft size={15} />
              </button>
              <label>
                <span>Page</span>
                <input
                  type="number"
                  min={1}
                  max={transcriptPageCount}
                  value={safeTranscriptPage + 1}
                  aria-label="Page number"
                  data-help="Type a page number to jump to it."
                  onChange={(event) => selectTranscriptPage(Number(event.target.value) - 1)}
                />
                <span>of {transcriptPageCount.toLocaleString()}</span>
              </label>
              <button
                type="button"
                aria-label="Next page"
                disabled={safeTranscriptPage >= transcriptPageCount - 1}
                onClick={() => selectTranscriptPage(safeTranscriptPage + 1)}
                data-help="Show the next page of the conversation."
              >
                <ChevronRight size={15} />
              </button>
            </div>
          </nav>
        ) : null}
        {preview && mode === "rendered" ? (
          displayTurns.length > 0 ? (
            <div className="session-transcript" ref={transcriptRef}>
              <Suspense fallback={null}>
              {pagedTurns.map((turn, index) => (
                <div className={`session-turn${turn.role ? ` role-${turn.role}` : ""}${activeFindTurn === safeTranscriptPage * SESSION_TRANSCRIPT_PAGE_SIZE + index ? " find-hit" : ""}`} key={safeTranscriptPage * SESSION_TRANSCRIPT_PAGE_SIZE + index}>
                  {turn.label ? <span className="session-turn-role">{turn.label}</span> : null}
                  <SessionTurnBody content={turn.content} />
                </div>
              ))}
              </Suspense>
            </div>
          ) : metadata ? (
            <SessionMetadataPanel metadata={metadata} />
          ) : (
            <div className="session-readable-empty" role="status">
              <MessageSquare size={20} />
              <strong>Nothing readable in this part</strong>
              <span>This part only holds tool output or your AI tool’s own bookkeeping. The raw text is under Source.</span>
            </div>
          )
        ) : null}
      </div>
    </div>
  );
}

function SessionMetadataPanel({ metadata }: { metadata: SessionMetadataSummary }) {
  const rows = [
    metadata.projectPath ? ["Project folder", metadata.projectPath] : null,
    metadata.model ? ["Model", metadata.model] : null,
    metadata.createdMs ? ["Created", formatTimestamp(metadata.createdMs)] : null,
    metadata.lastActivityMs ? ["Last activity", formatTimestamp(metadata.lastActivityMs)] : null,
    metadata.permissionMode ? ["Permission mode", metadata.permissionMode] : null,
    metadata.archived != null ? ["Archived", metadata.archived ? "Yes" : "No"] : null,
    metadata.enabledToolCount != null ? ["Enabled tools", String(metadata.enabledToolCount)] : null,
    metadata.mcpServerCount != null ? ["Connected tool servers", String(metadata.mcpServerCount)] : null
  ].filter((row): row is [string, string] => row !== null);

  return (
    <section className="session-metadata-summary">
      <div>
        <span>Conversation details</span>
        <h3>{metadata.title ?? "About this conversation"}</h3>
      </div>
      {metadata.initialMessage ? (
        <div className="session-metadata-intro">
          <span>First request</span>
          <p>{metadata.initialMessage}</p>
        </div>
      ) : null}
      <dl>
        {rows.map(([label, value]) => (
          <Fragment key={label}>
            <dt>{label}</dt>
            <dd>{value}</dd>
          </Fragment>
        ))}
      </dl>
    </section>
  );
}

export function SessionDetailsPanel({
  session,
  preview,
  linkedProject,
  canReveal,
  revealing,
  onReveal,
  onOpenProject,
  onOpenProtectedSettings,
  onCopyPath
}: {
  session: SessionDiscoveryCandidate;
  preview: SessionPreview | null;
  linkedProject: ProjectSummary | null;
  canReveal: boolean;
  revealing: boolean;
  onReveal: () => void;
  onOpenProject: (projectId: number) => void;
  onOpenProtectedSettings: () => void;
  onCopyPath: (path: string) => void;
}) {
  const hasMasked = Boolean(preview && preview.redactedCount > 0);
  return (
    <section className="pane-section">
      <SectionTitle icon={<Info size={15} />} label="Conversation details" />
      <dl className="inspector-list">
        <dt>Status</dt>
        <dd data-help="Conversations open read-only. Secrets stay hidden unless you choose to show them.">{preview?.revealed ? "Read-only · secrets shown on screen" : "Read-only · secrets hidden"}</dd>
        <dt>Path</dt>
        <dd className="session-detail-path" data-help="Where this conversation file is on your PC.">{session.path}</dd>
        <dt>File type</dt>
        <dd>{conversationKindText(session)}</dd>
        <dt>File size</dt>
        <dd>{preview ? formatBytes(preview.sizeBytes) : "Not known yet"}{preview?.truncated ? " · only part loaded so far" : ""}</dd>
        {preview?.createdMs ? (<><dt>Created</dt><dd data-help="When your AI tool first saved this conversation.">{formatTimestamp(preview.createdMs)}</dd></>) : null}
        {preview?.modifiedMs ? (<><dt>Modified</dt><dd data-help="When your AI tool last saved this conversation.">{formatTimestamp(preview.modifiedMs)}</dd></>) : null}
        <dt>Linked to</dt>
        <dd data-help={sessionAssociationHelpText(session)}>{sessionAssociationLabelText(session.association)}</dd>
        <dt>Project</dt>
        <dd>{linkedProject ? linkedProject.name : session.linkedProjectPaths.length > 0 ? session.linkedProjectPaths.join("; ") : "No project folder recorded"}</dd>
        <dt>Hidden secrets</dt>
        <dd>{hasMasked ? (preview?.revealed ? `${preview.redactedCount} shown` : `${preview?.redactedCount} hidden`) : "None found"}</dd>
      </dl>
      <div className="session-reader-actions">
        {linkedProject ? (
          <button className="secondary-button" type="button" onClick={() => onOpenProject(linkedProject.id)} data-help={`Open ${linkedProject.name}, the project this conversation is linked to.`}>
            <FolderOpen size={14} /> Open project
          </button>
        ) : null}
        <button className="secondary-button" type="button" onClick={() => onCopyPath(session.path)} data-help="Copy the full path of this conversation file.">
          <Copy size={14} /> Copy path
        </button>
        {hasMasked && !preview?.revealed ? (
          canReveal ? (
            <button className="secondary-button" type="button" disabled={revealing} onClick={onReveal} data-help="Show the hidden secrets on this screen only. Nothing is saved or made searchable. Allowed by your choice in Settings › Protected files.">
              <Eye size={14} /> {revealing ? "Showing…" : `Show ${preview?.redactedCount} hidden secret${preview?.redactedCount === 1 ? "" : "s"}`}
            </button>
          ) : (
            <button className="secondary-button" type="button" onClick={onOpenProtectedSettings} data-help="Showing hidden secrets is off. Open Settings › Protected files to allow it.">
              <Lock size={14} /> Allow in Protected files
            </button>
          )
        ) : null}
      </div>
      <p className="muted help-copy">Read-only. Nothing you view here is saved, made searchable or logged.</p>
    </section>
  );
}
