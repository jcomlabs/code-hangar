import { AlertTriangle, FileDiff, Lock, RefreshCcw, RotateCcw, Undo2 } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";

import { api } from "../../api";
import { continueMarkdownLine, mixedLineEndingChange, type MixedLineEndingChange } from "../../draftEditing";
import type { FileEditPreview } from "../../types";
import type { FilePreview } from "../../types";
import { formatBytes } from "../../ui";
import { encodingReadingNotice } from "../../standalone/textEncoding";
import { readableSourcePreviewText, rendersToNothing, shouldUseReadableSourcePreview } from "./previewDisplay";
import { CorrectionChecks } from "./CorrectionChecks";
import { SyntaxHighlightedSource } from "./SyntaxHighlightedSource";
import { NumberedSourcePreview } from "./NumberedSourcePreview";
import { PreviousVersions } from "./PreviousVersions";
import { ValueEditor } from "./ValueEditor";
import { ChangeReviewDialog } from "./ChangeReviewDialog";
import type { EditorBinding } from "./types";

export function LineEndingChangeNotice({ change }: { change: MixedLineEndingChange }) {
  const { before, after, resultingConvention } = change;
  return (
    <div className="change-review-fact warning" role="alert" aria-label="Line ending changes">
      <AlertTriangle size={17} />
      <span>
        <strong>Line endings will also change</strong>
        <small>This file mixes different line endings (the hidden characters that end each line). {resultingConvention === "mixed" ? "Your edit changes their order or how many there are." : resultingConvention === "none" ? "Your edited text has no line endings at all." : `Your edited text now uses ${resultingConvention} for every line ending.`}</small>
        <small>Original: {before.crlf} CRLF (Windows), {before.lf} LF, {before.cr} CR (legacy). Your edit: {after.crlf} CRLF, {after.lf} LF, {after.cr} CR.</small>
        <small>These are exact counts, not a count of changed lines, and adding or removing lines changes them too. The list of changed lines may not show them. Saving writes these line endings as well. To keep the file as it is, discard your changes.</small>
      </span>
    </div>
  );
}

export const APPLY_ON_TOP_OF_DISK_LABEL = "Apply my changes on top of the file as it is now";

export function TextEditReviewError({ message, onApplyOnTop, applying = false, applyMessage = null }: {
  message: string;
  /** Offered only where the editor can rebind its draft to the file's current text. */
  onApplyOnTop?: () => void;
  applying?: boolean;
  /** Why the last apply didn't happen (a conflict, an unreadable file). */
  applyMessage?: string | null;
}) {
  // The backend sentence is matched exactly; a plain headline replaces it on screen.
  const changedOnDisk = message === "Change review stopped: the file changed on disk. Reload it before reviewing your draft.";
  return <div className="edit-review-error" role="alert">
    <AlertTriangle size={15} />
    <div><span>{changedOnDisk ? "This file changed on disk after you started editing." : message}</span>{changedOnDisk ? <div className="help-copy">
      {onApplyOnTop ? <>
        <p>Nothing was saved. Your unsaved changes are still here in Edit text. Code Hangar can make the same edits in the file as it is now, as an unsaved change that you review before saving.</p>
        <p><button type="button" className="primary-button" disabled={applying} onClick={onApplyOnTop} data-help="Make your edits again in the text the file has now, as an unsaved change. Nothing is saved yet: Review change shows every difference first. If an edit touches lines that changed on disk too, nothing is applied and your text stays as it is.">{applying ? "Applying…" : APPLY_ON_TOP_OF_DISK_LABEL}</button></p>
        {applyMessage ? <p role="status">{applyMessage}</p> : null}
        <p>If an edit touches lines that changed on disk too, nothing is applied. Then do it by hand:</p>
      </> : <p>Nothing was saved. Your unsaved changes are still here in Edit text. Code Hangar doesn't merge the two versions, so:</p>}
      <ol>
        <li>Keep a copy of your text first: press the &ldquo;unsaved&rdquo; button at the top of the window, choose Copy text, and paste the text somewhere safe.</li>
        <li>Open this file again from the file tree and choose Source to read what it says now. Reloading doesn't replace your unsaved changes.</li>
        <li>When you've compared them, go back to Edit text and press Discard changes. Make the changes you still want to the current text, then press Review change again.</li>
      </ol>
    </div> : null}</div>
  </div>;
}

function TextChangeEditor({
  preview,
  editor,
  onContextMenu,
  onFileMutated,
  setStatusText,
  onUndoAiSession,
  onOpenRecap
}: {
  preview: FilePreview;
  editor: EditorBinding;
  onContextMenu?: (event: MouseEvent<HTMLElement>) => void;
  onFileMutated?: (nodeId: number) => void | Promise<void>;
  setStatusText?: (value: string) => void;
  onUndoAiSession?: (nodeId: number, sessionId: string) => Promise<boolean | void>;
  onOpenRecap?: () => void;
}) {
  const [review, setReview] = useState<FileEditPreview | null>(null);
  const [reviewing, setReviewing] = useState(false);
  const [reviewError, setReviewError] = useState<string | null>(null);
  const [applyingOnTop, setApplyingOnTop] = useState(false);
  const [applyOnTopMessage, setApplyOnTopMessage] = useState<string | null>(null);
  const reviewRequestRef = useRef(0);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const pendingCaretRef = useRef<number | null>(null);
  const baseline = editor.baseline ?? preview.source;
  const endingChange = useMemo(() => baseline != null && editor.draft != null ? mixedLineEndingChange(baseline, editor.draft) : null, [baseline, editor.draft]);

  useEffect(() => {
    setReview(null);
    setReviewError(null);
    setApplyOnTopMessage(null);
    setReviewing(false);
    reviewRequestRef.current += 1;
    return () => { reviewRequestRef.current += 1; };
  }, [editor.draft, baseline, preview.nodeId, preview.projectId]);

  // The draft text is re-rendered by React, so the caret has to be put back
  // after that render or it jumps to the end of the file on every Enter.
  useLayoutEffect(() => {
    const caret = pendingCaretRef.current;
    if (caret == null) return;
    pendingCaretRef.current = null;
    textareaRef.current?.setSelectionRange(caret, caret);
  }, [editor.draft]);

  function continueListOnEnter(event: KeyboardEvent<HTMLTextAreaElement>) {
    // Shift+Enter stays a plain newline, and a modifier belongs to a shortcut.
    if (event.key !== "Enter" || event.shiftKey || event.ctrlKey || event.metaKey || event.altKey) return;
    // Enter while composing commits the composition; it is not a new line.
    if (event.nativeEvent.isComposing) return;
    const element = event.currentTarget;
    const next = continueMarkdownLine(element.value, element.selectionStart, element.selectionEnd);
    if (!next) return;
    event.preventDefault();
    pendingCaretRef.current = next.caret;
    editor.onChange(next.text);
  }

  async function reviewDraft() {
    if (editor.draft == null || baseline == null) return;
    const request = ++reviewRequestRef.current;
    setReviewing(true);
    setReviewError(null);
    try {
      const result = editor.review
        ? await editor.review(editor.draft, baseline)
        : await api.fileEditPreview(preview.nodeId, editor.draft, baseline);
      if (request === reviewRequestRef.current) setReview(result);
    } catch (error) {
      if (request === reviewRequestRef.current) setReviewError(error instanceof Error ? error.message : String(error));
    } finally {
      if (request === reviewRequestRef.current) setReviewing(false);
    }
  }

  /** Only on the person's choice; on a conflict nothing changes and the manual steps stay. */
  async function applyOnTopOfDisk() {
    if (!editor.applyOnTopOfDisk) return;
    setApplyingOnTop(true);
    setApplyOnTopMessage(null);
    try {
      const result = await editor.applyOnTopOfDisk();
      // Applied: the draft and its baseline changed, and the review error clears with them.
      if (!result.applied) setApplyOnTopMessage(result.message);
    } finally {
      setApplyingOnTop(false);
    }
  }

  async function applyReviewed() {
    if (!review) return;
    if (await editor.onSave(review.afterHash)) setReview(null);
  }

  return (
    <div className="edit-pane change-text-pane">
      <div className="edit-toolbar">
        <button type="button" className="primary-button" disabled={!editor.dirty || editor.saving || reviewing || editor.draft == null} onClick={() => void reviewDraft()} data-help={editor.dirty ? "See exactly which lines change, plus the file's checks and Git status, before you save. Nothing is saved yet." : "Make a change to the text first, then review it here."}>
          {reviewing ? <><RefreshCcw className="spin" size={15} /> Reviewing…</> : <><FileDiff size={15} /> Review change</>}
        </button>
        <button type="button" disabled={!editor.dirty || editor.saving} onClick={editor.onRevert} data-help="Throw away your unsaved changes to this file and go back to its current text. Code Hangar asks first, and other files keep theirs."><Undo2 size={15} /> Discard changes</button>
        {editor.canUndo ? <button type="button" disabled={editor.saving} onClick={editor.onUndo} data-help="Put the file back to how it was before your last save. Code Hangar asks first."><RotateCcw size={15} /> Undo last change</button> : null}
        <span className={`edit-status${editor.dirty ? " dirty" : ""}`}>{editor.dirty ? "Unsaved changes" : "No changes"}</span>
      </div>
      <p className="muted help-copy">{editor.draftNote ?? "Your changes are kept while you move around Code Hangar, but they're not saved to disk until you press Review change and save them. They're lost when you close Code Hangar."}</p>
      {endingChange ? <LineEndingChangeNotice change={endingChange} /> : null}
      {reviewError ? <TextEditReviewError
        message={reviewError}
        onApplyOnTop={editor.applyOnTopOfDisk && editor.dirty ? () => void applyOnTopOfDisk() : undefined}
        applying={applyingOnTop || editor.saving}
        applyMessage={applyOnTopMessage}
      /> : null}
      {editor.canUndo && !editor.dirty && editor.savedNotice ? (
        <div className="change-applied-strip" role="status">
          <span>{editor.savedNotice}</span>
        </div>
      ) : null}
      {editor.canUndo && !editor.dirty && onOpenRecap ? (
        <div className="change-applied-strip" role="status">
          <span>Saved. The previous version is kept, so you can undo.</span>
          <button type="button" onClick={onOpenRecap} data-help="Open What changed for this project. Your save shows there as a Git change when Git tracks this file."><FileDiff size={14} /> See it in What changed</button>
        </div>
      ) : null}
      <textarea
        ref={textareaRef}
        className="edit-textarea"
        value={editor.draft ?? ""}
        disabled={editor.draft == null || editor.saving}
        spellCheck={false}
        onChange={(event) => editor.onChange(event.target.value)}
        onKeyDown={continueListOnEnter}
        onContextMenu={onContextMenu}
        aria-label="File text being edited"
      />
      {onFileMutated && setStatusText ? (
        <>
          <PreviousVersions nodeId={preview.nodeId} saving={editor.saving} onFileMutated={onFileMutated} setStatusText={setStatusText} onUndoAiSession={onUndoAiSession} />
          <CorrectionChecks projectId={preview.projectId} nodeId={preview.nodeId} busy={editor.saving || editor.dirty} onFileMutated={onFileMutated} setStatusText={setStatusText} />
        </>
      ) : null}
      {review ? (
        <ChangeReviewDialog
          preview={review}
          fileName={preview.displayName}
          applying={editor.saving}
          additionalNotice={endingChange ? <LineEndingChangeNotice change={endingChange} /> : undefined}
          onClose={() => setReview(null)}
          onApply={() => void applyReviewed()}
        />
      ) : null}
    </div>
  );
}

/** Why a file's contents aren't shown, read from the reason Code Hangar gives. */
export type HiddenContentsKind = "private" | "never" | "online-only" | "link" | "outside-projects";

/** A private file outside your projects: Code Hangar never shows it there, and no setting changes that. */
export const OUTSIDE_PROJECTS_PRIVATE_REASON = "This file's contents are hidden to protect private data. Code Hangar shows private files only inside your projects.";

/**
 * Only private files can be shown on request. Online-only files, links and
 * places that are never shown get no Show contents button and no Settings
 * link, because neither can help. A reason this doesn't recognise counts as a
 * private file, as before: showing it still goes through Code Hangar's own check.
 */
export function hiddenContentsKind(reason: string | null | undefined): HiddenContentsKind {
  const text = (reason ?? "").toLowerCase();
  if (text.includes("online-only")) return "online-only";
  // "cannot be revealed" is the demo data's wording for the same case.
  if (text.includes("never shown") || text.includes("cannot be revealed")) return "never";
  if (text.includes("is a link") || text.includes("link or junction")) return "link";
  if (text.includes("only inside your projects")) return "outside-projects";
  return "private";
}

export function PreviewPane({
  preview,
  onReveal,
  canReveal,
  onOpenProtectedSettings,
  onContextMenu,
  editing,
  valuesEditing,
  changeAuthorized = false,
  editor,
  onFileMutated,
  setStatusText,
  onUndoAiSession,
  onOpenRecap,
  onRequestEditing,
  outsideProjects = false
}: {
  preview: FilePreview;
  onReveal: () => void;
  canReveal: boolean;
  onOpenProtectedSettings: () => void;
  onContextMenu?: (event: MouseEvent<HTMLElement>) => void;
  editing?: boolean;
  valuesEditing?: boolean;
  changeAuthorized?: boolean;
  editor?: EditorBinding;
  onFileMutated?: (nodeId: number) => void | Promise<void>;
  setStatusText?: (value: string) => void;
  onUndoAiSession?: (nodeId: number, sessionId: string) => Promise<boolean | void>;
  onOpenRecap?: () => void;
  /** Opens Edit text, asking to turn editing on first when it's off; offered by the read-only file tools. */
  onRequestEditing?: () => void;
  /** Viewer: the file is outside your projects, so a private file is never shown and no setting is offered. */
  outsideProjects?: boolean;
}) {
  if (preview.state !== "ready") {
    // The heading says only that the contents aren't shown; the reason below says why.
    const kind = preview.state === "blocked" ? hiddenContentsKind(preview.blockedReason) : null;
    const privateFile = kind === "private" && !outsideProjects;
    const reason = outsideProjects && kind === "private" ? OUTSIDE_PROJECTS_PRIVATE_REASON : preview.blockedReason;
    return (
      <div className="blocked-preview">
        <Lock size={28} />
        <h2>{preview.state === "blocked" ? "Code Hangar doesn't show this file's contents" : "Code Hangar can't show this file"}</h2>
        <p>{reason}</p>
        {privateFile && canReveal ? <button type="button" data-help="Show this file's text on this screen only. Code Hangar asks first. The text isn't saved or searchable, and it's hidden again when you close Code Hangar." onClick={onReveal}>Show contents</button> : null}
        {privateFile && !canReveal ? (
          <small>
            <button className="inline-link" type="button" data-help="Open Settings › Protected files, where you choose whether private files can be shown. Places that are never shown, such as a .ssh folder, stay hidden." onClick={onOpenProtectedSettings}>
              Open Protected files
            </button>
          </small>
        ) : null}
      </div>
    );
  }
  const encodingNotice = encodingReadingNotice((preview as FilePreview & { textEncoding?: string | null }).textEncoding);
  const sizeNotice = preview.truncated ? (
    <div className="preview-notice">This file is long, so only its first {formatBytes(preview.previewLimitBytes)} is shown.</div>
  ) : preview.wasRevealed ? (
    <div className="preview-notice warning-tone">You're seeing a private file just this once. It isn't saved or searchable, and it's hidden again when you close Code Hangar.</div>
  ) : null;
  const notice = sizeNotice || encodingNotice ? <>{sizeNotice}{encodingNotice ? <div className="preview-notice" role="note">{encodingNotice}</div> : null}</> : null;
  if (valuesEditing && onFileMutated && setStatusText) {
    return <ValueEditor projectId={preview.projectId} nodeId={preview.nodeId} authorized={changeAuthorized} onFileMutated={onFileMutated} setStatusText={setStatusText} onUndoAiSession={onUndoAiSession} />;
  }
  if (editing && editor) {
    return <TextChangeEditor preview={preview} editor={editor} onContextMenu={onContextMenu} onFileMutated={onFileMutated} setStatusText={setStatusText} onUndoAiSession={onUndoAiSession} onOpenRecap={onOpenRecap} />;
  }
  // Reading a file can already compare its previous versions and run the quick
  // check: both only read. Restoring and project tests live in Edit text; when
  // editing is already on, the hints send the person there, not to turn it on.
  const readTools = editor?.available && onFileMutated && setStatusText ? (
    <div className="reader-file-tools">
      <PreviousVersions nodeId={preview.nodeId} saving={editor.saving} onFileMutated={onFileMutated} setStatusText={setStatusText} allowRestore={false} editingOn={changeAuthorized} onRequestEditing={onRequestEditing} />
      <CorrectionChecks projectId={preview.projectId} nodeId={preview.nodeId} busy={editor.saving} quickOnly editingOn={changeAuthorized} onFileMutated={onFileMutated} setStatusText={setStatusText} onRequestEditing={onRequestEditing} />
    </div>
  ) : null;
  if (preview.mode === "source") {
    return <>{notice}<NumberedSourcePreview source={preview.source ?? ""} path={preview.path} onContextMenu={onContextMenu} />{readTools}</>;
  }
  if (shouldUseReadableSourcePreview(preview)) {
    return <>{notice}<SyntaxHighlightedSource source={readableSourcePreviewText(preview)} path={preview.path} readable onContextMenu={onContextMenu} />{readTools}</>;
  }
  if (rendersToNothing(preview)) {
    // Not an error, and not an empty file: every line of it is syntax Markdown
    // hides. Saying so is the difference between a reader that looks broken and
    // one that explains itself.
    return <>{notice}<div className="preview-notice">Nothing in this file is shown when rendered. It holds only blank space or Markdown that stays hidden, such as comments or link definitions. Open Source to read it.</div>{readTools}</>;
  }
  return <>{notice}<div className="markdown-preview" onContextMenu={onContextMenu} dangerouslySetInnerHTML={{ __html: preview.renderedHtml ?? "" }} />{readTools}</>;
}
