import { AlertTriangle, FileDiff, RefreshCcw, SlidersHorizontal } from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";

import { api } from "../../api";
import { beginFileWrite, fileNameForWrite } from "../../editLifecycle";
import { countLineEndings } from "../../fileDrafts";
import type { EditableValue, EditableValueSet, FileEditPreview, ValueEditRequest } from "../../types";
import { ChangeReviewDialog } from "./ChangeReviewDialog";
import { CorrectionChecks } from "./CorrectionChecks";
import { PreviousVersions } from "./PreviousVersions";
import { completeValueDraftApply, discardValueDrafts, reconcileValueDrafts, setValueDraft, useValueDraftFile, type KnownValueApply } from "../../valueDrafts";
import { applyValueStringInput, hasMixedValueLineEndings, normalizeValueInput, type ValueInputSnapshot } from "./valueStringInput";
import { useInlineConfirmFocus } from "../../useInlineConfirmFocus";

export function ValueStringInput({ id, label, draft, baseline, disabled, onChange }: {
  id: string;
  label: string;
  draft: string;
  baseline: string;
  disabled: boolean;
  onChange: (text: string) => void;
}) {
  const before = useRef<ValueInputSnapshot | null>(null);
  const transferText = useRef<string | null>(null);
  const detach = useRef<(() => void) | null>(null);
  const [rejection, setRejection] = useState<{ draft: string; message: string } | null>(null);
  const mixed = hasMixedValueLineEndings(baseline) || hasMixedValueLineEndings(draft);
  const bindInput = useCallback((element: HTMLTextAreaElement | null) => {
    detach.current?.();
    detach.current = null;
    before.current = null;
    transferText.current = null;
    if (!element) return;
    // Listen to native beforeinput: React's compatibility event does not expose
    // all InputEvent inputType/data combinations. Teardown follows ref lifetime.
    const capture = (event: Event) => {
      const input = event as InputEvent;
      if (mixed && input.inputType === "deleteByDrag") {
        event.preventDefault();
        before.current = null;
        transferText.current = null;
        setRejection({ draft, message: "Dragging text doesn't work when line breaks are mixed, so your text stays as it was. Use Cut and Paste instead." });
        return;
      }
      const transferred = ["insertFromPaste", "insertFromDrop"].includes(input.inputType)
        ? transferText.current ?? input.dataTransfer?.getData("text/plain") ?? null : null;
      before.current = {
        draft, domValue: element.value, start: element.selectionStart, end: element.selectionEnd,
        inputType: input.inputType, data: transferred ?? input.data ?? null, composing: input.isComposing
      };
      transferText.current = null;
    };
    element.addEventListener("beforeinput", capture);
    detach.current = () => element.removeEventListener("beforeinput", capture);
  }, [draft, mixed]);
  const counts = countLineEndings(draft);
  const originalCounts = countLineEndings(baseline);
  const note = mixed ? "Mixed line breaks: the existing ones stay exactly as they are. New line breaks use LF."
    : originalCounts.crlf ? "Line breaks stay CRLF (Windows)." : originalCounts.cr ? "Line breaks stay CR (legacy)." : null;
  const error = rejection?.draft === draft ? rejection.message : null;
  const description = [note ? `${id}-line-breaks` : null, error ? `${id}-input-error` : null].filter(Boolean).join(" ") || undefined;
  return (
    <div className="value-string-control">
      <textarea ref={bindInput} id={id} aria-label={label} aria-describedby={description}
        value={normalizeValueInput(draft)} rows={Math.min(6, counts.crlf + counts.cr + counts.lf + 1)} disabled={disabled}
        data-help="Edit this text, line breaks included. Press Review to see the change before this one value is saved."
        onPaste={(event) => { transferText.current = event.clipboardData.getData("text/plain"); }}
        onDragStart={(event) => {
          if (!mixed) return;
          event.preventDefault();
          before.current = null;
          transferText.current = null;
          setRejection({ draft, message: "Dragging text doesn't work when line breaks are mixed, so your text stays as it was. Use Cut and Paste instead." });
        }}
        onDrop={(event) => {
          const text = event.dataTransfer.types.includes("text/plain") ? event.dataTransfer.getData("text/plain") : null;
          if (mixed && text === null) {
            event.preventDefault();
            before.current = null;
            transferText.current = null;
            setRejection({ draft, message: "Only plain text can be dropped here, so your text stays as it was. Paste plain text instead." });
            return;
          }
          transferText.current = text;
        }}
        onChange={(event) => {
          const result = applyValueStringInput(draft, baseline, event.currentTarget.value, before.current);
          before.current = null;
          transferText.current = null;
          if (disabled) return;
          if (!result.accepted) {
            event.currentTarget.value = normalizeValueInput(result.text);
            setRejection({ draft, message: result.message });
            return;
          }
          setRejection(null);
          onChange(result.text);
        }} />
      {note ? <small id={`${id}-line-breaks`} className="value-input-note">{note}</small> : null}
      {error ? <small id={`${id}-input-error`} className="value-input-note" role="alert">{error}</small> : null}
    </div>
  );
}

export function ValueEditorForm({
  valueSet,
  drafts,
  savingId,
  reviewingId,
  onDraftChange,
  onReview
}: {
  valueSet: EditableValueSet;
  drafts: Record<string, string>;
  savingId: string | null;
  reviewingId: string | null;
  onDraftChange: (valueId: string, draft: string) => void;
  onReview: (value: EditableValue) => void;
}) {
  return (
    <div className="value-list">
      {valueSet.values.map((value) => {
        const draft = drafts[value.id] ?? value.displayValue;
        const dirty = draft !== value.displayValue;
        return (
          <div className="value-row" key={value.id}>
            <label htmlFor={`value-${value.id}`}>
              <strong>{value.label}</strong>
              <span>{value.path}</span>
            </label>
            <div className="value-control">
              {value.kind === "boolean" ? (
                <label className="value-toggle">
                  <input id={`value-${value.id}`} aria-label={value.label === value.path ? value.label : `${value.label} (${value.path})`} type="checkbox" checked={draft === "true"} onChange={(event) => onDraftChange(value.id, String(event.target.checked))} disabled={savingId !== null} />
                  <span>{draft === "true" ? "On" : "Off"}</span>
                </label>
              ) : value.kind === "string" ? (
                <ValueStringInput id={`value-${value.id}`} label={value.label === value.path ? value.label : `${value.label} (${value.path})`} draft={draft} baseline={value.displayValue} disabled={savingId !== null} onChange={(text) => onDraftChange(value.id, text)} />
              ) : (
                <div className={value.kind === "color" ? "value-color-control" : undefined}>
                  {value.kind === "color" && /^#[0-9a-f]{6}$/i.test(draft) ? <span className="value-color-swatch" style={{ backgroundColor: draft }} aria-hidden="true" /> : null}
                  <input id={`value-${value.id}`} aria-label={value.label === value.path ? value.label : `${value.label} (${value.path})`} type="text" value={draft}
                    data-help={value.kind === "number" ? "Type the number exactly as it should appear in the file. Review checks it, and Code Hangar never rounds or converts it." : value.kind === "color" ? "Type the colour as it should appear in the file, for example #12abef. Press Review to see the change before it's saved." : undefined}
                    onChange={(event) => onDraftChange(value.id, event.target.value)} disabled={savingId !== null} />
                </div>
              )}
              <button className="secondary-button compact value-save value-review-button" type="button" aria-label={`Review change to ${value.label}`} data-help={dirty ? "See exactly what changes in the file, then save this one value." : "Change this value first, then review it here."} onClick={() => onReview(value)} disabled={!dirty || savingId !== null || reviewingId !== null}>
                {reviewingId === value.id ? <RefreshCcw className="spin" size={15} /> : <FileDiff size={15} />} Review
              </button>
            </div>
          </div>
        );
      })}
    </div>
  );
}

export const ValueEditor = memo(function ValueEditor({
  projectId,
  nodeId,
  authorized,
  onFileMutated,
  setStatusText,
  onUndoAiSession
}: {
  projectId: number;
  nodeId: number;
  authorized: boolean;
  onFileMutated: (nodeId: number) => void | Promise<void>;
  setStatusText: (value: string) => void;
  onUndoAiSession?: (nodeId: number, sessionId: string) => Promise<boolean | void>;
}) {
  const [set, setSet] = useState<EditableValueSet | null>(null);
  const retained = useValueDraftFile(projectId, nodeId);
  const drafts = useMemo(() => Object.fromEntries((retained?.drafts ?? [])
    .filter((draft) => !draft.conflict && draft.expectedSourceHash === set?.sourceHash)
    .map((draft) => [draft.value.id, draft.text])), [retained, set?.sourceHash]);
  const conflicts = retained?.drafts.filter((draft) => draft.conflict) ?? [];
  const [discardKey, setDiscardKey] = useState<string | null>(null);
  // Keyboard focus (UI-7): opening the confirmation focuses Keep it; Keep it or
  // Escape goes back to Discard old text…; after a discard, the next conflict's
  // Discard old text…, then the previous one's, then the Reload button.
  const reloadButtonRef = useRef<HTMLButtonElement>(null);
  const discardConfirm = useInlineConfirmFocus(discardKey, () => [reloadButtonRef.current]);
  const keepOldText = () => {
    discardConfirm.markCancelled();
    setDiscardKey(null);
  };
  const loadVersion = useRef(0);
  const reviewVersion = useRef(0);
  const scopeRef = useRef(`${projectId}:${nodeId}`);
  scopeRef.current = `${projectId}:${nodeId}`;
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [savingId, setSavingId] = useState<string | null>(null);
  const [reviewingId, setReviewingId] = useState<string | null>(null);
  const [pending, setPending] = useState<{ draftKey: string; value: EditableValue; request: ValueEditRequest; preview: FileEditPreview } | null>(null);

  const load = useCallback(async (applied?: KnownValueApply) => {
    const scope = `${projectId}:${nodeId}`;
    const version = scopeRef.current === scope ? ++loadVersion.current : -1;
    const isCurrent = () => scopeRef.current === scope && version === loadVersion.current;
    if (isCurrent()) {
      reviewVersion.current += 1;
      setLoading(true);
      setError(null);
      setPending(null);
    }
    try {
      const loaded = await api.editableValues(nodeId);
      if (applied) completeValueDraftApply(projectId, nodeId, applied, loaded);
      else reconcileValueDrafts(projectId, loaded);
      if (isCurrent()) setSet(loaded);
    } catch (cause) {
      if (applied) completeValueDraftApply(projectId, nodeId, applied, null);
      if (isCurrent()) {
        setSet(null);
        setError(cause instanceof Error ? cause.message : String(cause));
      }
    } finally {
      if (isCurrent()) setLoading(false);
    }
  }, [nodeId, projectId]);

  useEffect(() => {
    setSet(null);
    setDiscardKey(null);
    setSavingId(null);
    setReviewingId(null);
    void load();
    return () => { loadVersion.current += 1; reviewVersion.current += 1; };
  }, [load]);

  function requestFor(value: EditableValue): { draftKey: string; request: ValueEditRequest } | null {
    if (!set) return null;
    const draft = retained?.drafts.find((item) => !item.conflict && item.value.id === value.id && item.expectedSourceHash === set.sourceHash);
    if (!draft || draft.text === value.displayValue) return null;
    return {
      draftKey: draft.key,
      request: {
        valueId: draft.value.id,
        expectedSourceHash: draft.expectedSourceHash,
        expectedRawValue: draft.value.rawValue,
        newValue: draft.text
      }
    };
  }

  async function review(value: EditableValue) {
    if (!authorized) {
      setError("Editing is off for this project. Turn it on, then review the value again.");
      return;
    }
    const draft = requestFor(value);
    if (!draft) return;
    const version = ++reviewVersion.current;
    setReviewingId(value.id);
    setError(null);
    try {
      const preview = await api.previewValueEdit(nodeId, draft.request);
      if (version === reviewVersion.current) setPending({ value, ...draft, preview });
    } catch (cause) {
      const message = cause instanceof Error ? cause.message : String(cause);
      if (version === reviewVersion.current) {
        setError(message);
        setStatusText(message);
      }
    } finally {
      if (version === reviewVersion.current) setReviewingId(null);
    }
  }

  async function applyPending() {
    if (!pending) return;
    if (!authorized) {
      setPending(null);
      setError("Editing is off for this project. Turn it on, then review the value again. Nothing was saved.");
      return;
    }
    const scope = `${projectId}:${nodeId}`;
    setSavingId(pending.value.id);
    let releaseWrite: (() => void) | undefined;
    try {
      releaseWrite = beginFileWrite(`Saving ${pending.value.label} in ${fileNameForWrite(set?.path)}`);
      const result = await api.applyValueEdit(nodeId, pending.request, pending.preview.afterHash);
      if (scopeRef.current === scope) setPending(null);
      // Reconcile surviving drafts before navigation/refresh can unmount this editor.
      await load({
        draftKey: pending.draftKey,
        beforeHash: pending.request.expectedSourceHash,
        afterHash: result.sourceHash,
        beforeValue: pending.value,
        afterValue: result.value
      });
      await onFileMutated(nodeId);
      setStatusText(result.message);
    } catch (cause) {
      const message = cause instanceof Error ? cause.message : String(cause);
      if (scopeRef.current === scope) setError(message);
      setStatusText(message);
    } finally {
      releaseWrite?.();
      if (scopeRef.current === scope) setSavingId(null);
    }
  }

  if (loading && (!set || set.nodeId !== nodeId)) {
    return <div className="value-editor-state" role="status"><RefreshCcw className="spin" size={20} /><strong>Finding values you can change…</strong></div>;
  }

  if (!set || set.nodeId !== nodeId) {
    return (
      <div className="value-editor-state error" role="alert">
        <AlertTriangle size={20} />
        <strong>Couldn't read this file's values</strong>
        <p>{error}</p>
        {retained?.drafts.length ? <p>{retained.drafts.length === 1 ? "Your 1 unsaved value is kept. Try again to compare it with the file now." : `Your ${retained.drafts.length} unsaved values are kept. Try again to compare them with the file now.`}</p> : null}
        <button type="button" data-help="Read this file's values again. Your unsaved values are kept." onClick={() => void load()}><RefreshCcw size={15} /> Try again</button>
      </div>
    );
  }

  return (
    <div className="value-editor">
      <header className="value-editor-heading">
        <SlidersHorizontal size={18} />
        <div>
          <h2>Values</h2>
          <p>{set.values.length === 1 ? "1 value" : `${set.values.length} values`} you can change in this {set.format.toUpperCase()} file. Change one, then press Review to see the change and save it. Each value is saved on its own.</p>
        </div>
        <button ref={reloadButtonRef} className="icon-button" type="button" aria-label="Reload values" data-help="Read the file again. Your unsaved values are kept; if the file changed, they're set aside below for you to compare." onClick={() => void load()} disabled={loading || savingId !== null}>
          <RefreshCcw className={loading ? "spin" : ""} size={16} />
        </button>
      </header>
      {error ? <div className="value-editor-error" role="alert"><AlertTriangle size={15} /><span>{error}</span></div> : null}
      {retained?.drafts.length ? <p className="muted help-copy">{retained.drafts.length === 1 ? "1 unsaved value is" : `${retained.drafts.length} unsaved values are`} kept while you move around Code Hangar. They're lost when you close Code Hangar.</p> : null}
      {conflicts.length > 0 ? (
        <section className="value-editor-error" aria-label="Changes to check">
          <div>
            <strong>Changes to check: the file changed after you edited these values</strong>
            <p>Your earlier text is kept below. Copy what you still want into the field further down, then discard the old text.</p>
            {conflicts.map((draft) => (
              <div key={draft.key} className="value-row">
                <label><strong>{draft.originalValue.label}</strong><span>{draft.originalValue.path}</span><textarea aria-label={`Your earlier text for ${draft.originalValue.label}`} readOnly value={draft.text} /></label>
                <small>{draft.conflict}</small>
                {discardKey === draft.key ? (
                  <div className="button-row" role="group" aria-label={`Discard your earlier text for ${draft.originalValue.label}`} onKeyDown={discardConfirm.onConfirmKeyDown(keepOldText, false)}>
                    <button type="button" autoFocus data-help="Keep your earlier text here so you can still copy it." onClick={keepOldText}>Keep it</button>
                    <button type="button" data-help="Throw away this earlier text for good. The file doesn't change." onClick={() => {
                      // Before the row goes: where focus lands once it has.
                      discardConfirm.rememberNeighbours(conflicts.map((item) => item.key), draft.key);
                      discardValueDrafts(projectId, nodeId, draft.key);
                      setDiscardKey(null);
                    }}>Discard this text</button>
                  </div>
                ) : <button type="button" ref={discardConfirm.triggerRef(draft.key)} data-help="Throw away this earlier text. You confirm first, and the file doesn't change." onClick={() => setDiscardKey(draft.key)}>Discard old text…</button>}
              </div>
            ))}
          </div>
        </section>
      ) : null}
      <ValueEditorForm
        valueSet={set}
        drafts={drafts}
        savingId={savingId}
        reviewingId={reviewingId}
        onDraftChange={(valueId, draft) => {
          reviewVersion.current += 1;
          setReviewingId(null);
          const value = set.values.find((candidate) => candidate.id === valueId);
          if (value) setValueDraft(projectId, set, value, draft);
          setPending(null);
        }}
        onReview={(value) => void review(value)}
      />
      <PreviousVersions nodeId={nodeId} saving={savingId !== null} onFileMutated={async (changedNodeId) => { await onFileMutated(changedNodeId); await load(); }} setStatusText={setStatusText} onUndoAiSession={onUndoAiSession} />
      <CorrectionChecks projectId={projectId} nodeId={nodeId} busy={savingId !== null || (retained?.drafts.length ?? 0) > 0} onFileMutated={async (changedNodeId) => { await onFileMutated(changedNodeId); await load(); }} setStatusText={setStatusText} />
      {pending ? (
        <ChangeReviewDialog
          preview={pending.preview}
          fileName={set.path.split(/[\\/]/).pop() ?? "file"}
          title={`Review ${pending.value.label}`}
          applyLabel="Save this value"
          applying={savingId !== null}
          onClose={() => setPending(null)}
          onApply={() => void applyPending()}
        />
      ) : null}
    </div>
  );
});
