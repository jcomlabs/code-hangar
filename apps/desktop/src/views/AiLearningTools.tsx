import { memo, useMemo, useRef, useState } from "react";
import { BookOpen, ChevronDown, Loader2, MessageCircleQuestion, NotebookPen, Trash2 } from "lucide-react";
import { connectorApi as api } from "../connectorApi";
import type {
  AiExplainPreview,
  AiFollowUpResult,
  AiGlossaryEntry,
  AiGlossaryState,
  AiProviderConfig,
  AiWalkthroughPreview,
  CodeAnnotation
} from "../types";
import type { AiExplainTarget } from "./AiAssist";
import { AiUsageMeter } from "./AiUsageMeter";
import { AiMarkdown } from "./AiMarkdown";
import { WalkthroughAnswer, type WalkthroughAnswerValue } from "./WalkthroughAnswer";
import { useInlineConfirmFocus } from "../useInlineConfirmFocus";
import "./ai-learning.css";

type Level = "vibe" | "engineer";

export function matchingSeedTerms(text: string, seeds: AiGlossaryEntry[]): AiGlossaryEntry[] {
  const normalized = ` ${text.toLocaleLowerCase()} `;
  return seeds.filter((entry) => {
    const term = entry.term.toLocaleLowerCase();
    return new RegExp(`(^|[^a-z0-9])${term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}([^a-z0-9]|$)`, "i").test(normalized);
  });
}

// How a request about one section settled. `stale`: the person picked another section while it
// was out, so its answer, estimate or error belongs to a section no longer shown and is dropped.
export type SectionSettled<T> = { kind: "ok"; value: T } | { kind: "error"; error: unknown } | { kind: "stale" };

export async function settleForSection<T>(section: string, currentSection: () => string, request: () => Promise<T>): Promise<SectionSettled<T>> {
  try {
    const value = await request();
    return currentSection() === section ? { kind: "ok", value } : { kind: "stale" };
  } catch (error) {
    return currentSection() === section ? { kind: "error", error } : { kind: "stale" };
  }
}

function costLine(tokens: number, config: AiProviderConfig, destination: string) {
  // With Explain with AI off nothing can be sent, so there is no "Sends …" line to show.
  if (config.mode === "off") return null;
  return (
    <small className="ai-learning-cost" data-help="About how much text this sends and where it goes. It's an estimate, not the exact request and not a bill.">
      Sends about {tokens.toLocaleString()} tokens to {destination}.{config.mode === "local" ? " Stays on this PC." : ""}
    </small>
  );
}

// Backend anchor states stay the CSS class; people read these words instead.
// Typed on every backend state, so a new state can't reach the screen as a raw word.
const ANCHOR_STATE_LABEL: Record<CodeAnnotation["anchorState"], string> = {
  current: "Still matches",
  moved: "Passage moved",
  ambiguous: "Matches several places",
  stale: "Passage changed",
  unchecked: "Not checked yet"
};

export const AiLearningTools = memo(function AiLearningTools({
  target,
  config,
  model,
  level,
  destination,
  canSend,
  explanation
}: {
  target: AiExplainTarget;
  config: AiProviderConfig;
  model: string;
  level: Level;
  destination: string;
  canSend: boolean;
  explanation: string;
}) {
  const [walkthrough, setWalkthrough] = useState<AiWalkthroughPreview | null>(null);
  const [selectedSections, setSelectedSections] = useState<string[]>([]);
  const [walkthroughResult, setWalkthroughResult] = useState<WalkthroughAnswerValue | null>(null);
  const [walkthroughBusy, setWalkthroughBusy] = useState(false);
  const [walkthroughError, setWalkthroughError] = useState<string | null>(null);

  const [followSection, setFollowSection] = useState("");
  // The section shown now, read when a request settles (a closure holds the one it began with).
  const followSectionRef = useRef("");
  const [conversationId, setConversationId] = useState<string | null>(null);
  const [followQuestion, setFollowQuestion] = useState("");
  const [followPreview, setFollowPreview] = useState<AiExplainPreview | null>(null);
  const [followAnswers, setFollowAnswers] = useState<AiFollowUpResult[]>([]);
  const [followBusy, setFollowBusy] = useState(false);
  const [followError, setFollowError] = useState<string | null>(null);

  const [glossary, setGlossary] = useState<AiGlossaryState | null>(null);
  const [glossaryBusy, setGlossaryBusy] = useState(false);
  const [glossaryError, setGlossaryError] = useState<string | null>(null);

  const [annotations, setAnnotations] = useState<CodeAnnotation[]>([]);
  const [note, setNote] = useState("");
  const [annotationsLoaded, setAnnotationsLoaded] = useState(false);
  const [annotationBusy, setAnnotationBusy] = useState(false);
  const [annotationError, setAnnotationError] = useState<string | null>(null);
  const [annotationDeleteId, setAnnotationDeleteId] = useState<number | null>(null);
  const [annotationDeleteAcknowledged, setAnnotationDeleteAcknowledged] = useState(false);
  // Keyboard focus (UI-7): opening the confirmation focuses its checkbox; Cancel
  // or Escape goes back to that note's delete button; after a delete, the next
  // note's delete button, then the previous one's, then the note box.
  const noteTextareaRef = useRef<HTMLTextAreaElement>(null);
  const annotationConfirm = useInlineConfirmFocus(
    annotationDeleteId === null ? null : `a-${annotationDeleteId}`,
    () => [noteTextareaRef.current]
  );
  const cancelAnnotationDelete = () => {
    annotationConfirm.markCancelled();
    setAnnotationDeleteId(null);
    setAnnotationDeleteAcknowledged(false);
  };

  const combinedLearningText = useMemo(
    () => [explanation, walkthroughResult?.text, ...followAnswers.map((answer) => answer.answer)].join("\n"),
    [explanation, followAnswers, walkthroughResult]
  );
  const suggestedTerms = useMemo(
    () => matchingSeedTerms(combinedLearningText, glossary?.seeds ?? []),
    [combinedLearningText, glossary?.seeds]
  );
  const selectedCost = useMemo(() => {
    if (!walkthrough) return 0;
    const chosen = walkthrough.sections.filter((section) => selectedSections.includes(section.id));
    return chosen.reduce((sum, section) => sum + section.estTokens, 0) + chosen.length * 24;
  }, [selectedSections, walkthrough]);
  const selectedBatchBytes = useMemo(() => {
    if (!walkthrough) return 0;
    return 23 + walkthrough.sections
      .filter((section) => selectedSections.includes(section.id))
      .reduce((sum, section) => sum + section.contextBytes, 0);
  }, [selectedSections, walkthrough]);
  const batchTooLarge = Boolean(walkthrough && selectedBatchBytes > walkthrough.maxBatchBytes);

  const loadWalkthrough = async () => {
    if (target.kind !== "file" || walkthrough || walkthroughBusy) return;
    setWalkthroughBusy(true);
    setWalkthroughError(null);
    try {
      const preview = await api.aiWalkthroughPreview(target.nodeId);
      setWalkthrough(preview);
      const ids = preview.defaultSectionIds;
      setSelectedSections(ids);
      followSectionRef.current = preview.sections[0]?.id ?? "";
      setFollowSection(followSectionRef.current);
    } catch (error) {
      setWalkthroughError(error instanceof Error ? error.message : String(error));
    } finally {
      setWalkthroughBusy(false);
    }
  };

  const toggleSection = (id: string) => {
    setSelectedSections((current) => current.includes(id) ? current.filter((item) => item !== id) : [...current, id]);
  };

  const sendWalkthrough = async () => {
    if (target.kind !== "file" || !canSend || selectedSections.length === 0 || batchTooLarge) return;
    const sentSections = walkthrough?.sections.filter((section) => selectedSections.includes(section.id)) ?? [];
    setWalkthroughBusy(true);
    setWalkthroughError(null);
    try {
      const text = await api.aiWalkthroughFile(target.nodeId, selectedSections, level, model);
      setWalkthroughResult({ text, sections: sentSections });
    } catch (error) {
      setWalkthroughError(error instanceof Error ? error.message : String(error));
    } finally {
      setWalkthroughBusy(false);
    }
  };

  const changeFollowSection = (sectionId: string) => {
    followSectionRef.current = sectionId;
    setFollowSection(sectionId);
    setConversationId(null);
    setFollowAnswers([]);
    setFollowPreview(null);
    setFollowError(null);
  };

  const previewFollowUp = async () => {
    if (target.kind !== "file" || !followSection || !followQuestion.trim()) return;
    const section = followSection;
    setFollowBusy(true);
    setFollowError(null);
    const settled = await settleForSection(section, () => followSectionRef.current, () => api.aiFollowUpPreview(
      target.nodeId,
      section,
      conversationId,
      followQuestion.trim()
    ));
    if (settled.kind === "ok") {
      setFollowPreview(settled.value);
    } else if (settled.kind === "error") {
      setFollowPreview(null);
      setFollowError(settled.error instanceof Error ? settled.error.message : String(settled.error));
    }
    setFollowBusy(false);
  };

  const sendFollowUp = async () => {
    if (target.kind !== "file" || !canSend || !followPreview || !followQuestion.trim()) return;
    const section = followSection;
    setFollowBusy(true);
    setFollowError(null);
    const settled = await settleForSection(section, () => followSectionRef.current, () => api.aiFollowUp(
      target.nodeId,
      section,
      conversationId,
      followQuestion.trim(),
      level,
      model
    ));
    if (settled.kind === "ok") {
      const answer = settled.value;
      setConversationId(answer.conversationId);
      setFollowAnswers((current) => [...current, answer]);
      setFollowQuestion("");
      setFollowPreview(null);
    } else if (settled.kind === "error") {
      setFollowError(settled.error instanceof Error ? settled.error.message : String(settled.error));
    }
    setFollowBusy(false);
  };

  const loadGlossary = async () => {
    if (glossary || glossaryBusy) return;
    setGlossaryBusy(true);
    setGlossaryError(null);
    try {
      setGlossary(await api.aiGlossaryState());
    } catch (error) {
      setGlossaryError(error instanceof Error ? error.message : String(error));
    } finally {
      setGlossaryBusy(false);
    }
  };

  const toggleGlossary = async () => {
    if (!glossary || glossaryBusy) return;
    setGlossaryBusy(true);
    setGlossaryError(null);
    try {
      setGlossary(await api.setAiGlossaryEnabled(!glossary.enabled));
    } catch (error) {
      setGlossaryError(error instanceof Error ? error.message : String(error));
    } finally {
      setGlossaryBusy(false);
    }
  };

  const rememberTerms = async () => {
    if (!glossary?.enabled || suggestedTerms.length === 0) return;
    setGlossaryBusy(true);
    setGlossaryError(null);
    try {
      setGlossary(await api.aiGlossaryRecord(suggestedTerms.slice(0, 12).map((entry) => entry.term)));
    } catch (error) {
      setGlossaryError(error instanceof Error ? error.message : String(error));
    } finally {
      setGlossaryBusy(false);
    }
  };

  const loadAnnotations = async () => {
    if (target.kind !== "text" || annotationsLoaded || annotationBusy) return;
    setAnnotationBusy(true);
    setAnnotationError(null);
    try {
      setAnnotations(await api.aiAnnotationsForNode(target.nodeId));
      setAnnotationsLoaded(true);
    } catch (error) {
      setAnnotationError(error instanceof Error ? error.message : String(error));
    } finally {
      setAnnotationBusy(false);
    }
  };

  const addAnnotation = async () => {
    if (target.kind !== "text" || !note.trim() || annotationBusy) return;
    setAnnotationBusy(true);
    setAnnotationError(null);
    try {
      await api.aiAnnotationAdd(target.nodeId, target.snippet, note.trim());
      setNote("");
      setAnnotations(await api.aiAnnotationsForNode(target.nodeId));
      setAnnotationsLoaded(true);
    } catch (error) {
      setAnnotationError(error instanceof Error ? error.message : String(error));
    } finally {
      setAnnotationBusy(false);
    }
  };

  const deleteAnnotation = async (annotationId: number) => {
    if (target.kind !== "text" || annotationBusy || annotationDeleteId !== annotationId || !annotationDeleteAcknowledged) return;
    // Before the row goes: where focus lands once it has.
    annotationConfirm.rememberNeighbours(annotations.map((annotation) => `a-${annotation.id}`), `a-${annotationId}`);
    setAnnotationBusy(true);
    setAnnotationError(null);
    try {
      await api.aiAnnotationDelete(target.nodeId, annotationId);
      setAnnotations((current) => current.filter((annotation) => annotation.id !== annotationId));
      setAnnotationDeleteId(null);
      setAnnotationDeleteAcknowledged(false);
    } catch (error) {
      setAnnotationError(error instanceof Error ? error.message : String(error));
    } finally {
      setAnnotationBusy(false);
    }
  };

  return (
    <div className="ai-learning-tools">
      {target.kind === "file" ? (
        <details onToggle={(event) => { if (event.currentTarget.open) void loadWalkthrough(); }}>
          <summary data-help="Lists this file's parts so you can pick which ones to explain. Opening this sends nothing; Walk through selected (sends now) does."><BookOpen size={14} /> Walk me through this file <ChevronDown size={13} /></summary>
          <div className="ai-learning-body">
            {walkthroughBusy && !walkthrough ? <Loader2 className="ai-spin" size={15} /> : null}
            {walkthroughError ? <p className="ai-blocked">{walkthroughError}</p> : null}
            {walkthrough?.blocked.length ? <p className="ai-blocked">{walkthrough.blocked.join(" ")}</p> : null}
            {walkthrough && walkthrough.sections.length > 0 ? (
              <>
                <div className="ai-section-list">
                  {walkthrough.sections.map((section) => (
                    <label key={section.id} data-help={`Include ${section.title} (lines ${section.startLine}–${section.endLine}) in the next walkthrough. Ticking it sends nothing.`}>
                      <input type="checkbox" checked={selectedSections.includes(section.id)} onChange={() => toggleSection(section.id)} />
                      <span><strong>{section.title}</strong><small>Lines {section.startLine}–{section.endLine} · about {section.estTokens.toLocaleString()} tokens</small></span>
                    </label>
                  ))}
                </div>
                <small className="muted">
                  This file has {walkthrough.sections.length} {walkthrough.sections.length === 1 ? "part" : "parts"}. You can send up to {Math.round(walkthrough.maxBatchBytes / 1024)} KB at a time, so tick later parts next time to keep going.
                </small>
                {batchTooLarge ? <p className="ai-blocked">That&apos;s too much for one send. Untick a few parts.</p> : null}
                {costLine(selectedCost, config, destination)}
                <AiUsageMeter projectedInputTokens={selectedCost} providerMode={config.mode} />
                <button type="button" className="secondary-button" disabled={!canSend || selectedSections.length === 0 || batchTooLarge || walkthroughBusy} onClick={() => void sendWalkthrough()}
                  data-help="Sends the ticked parts of this file to your AI now, without the exact-request step. Needs Explain with AI set up and at least one part ticked. It never edits the file.">
                  {walkthroughBusy ? <Loader2 className="ai-spin" size={14} /> : <BookOpen size={14} />} Walk through selected (sends now)
                </button>
                {walkthroughResult ? <WalkthroughAnswer answer={walkthroughResult} /> : null}
              </>
            ) : null}
          </div>
        </details>
      ) : <p className="muted ai-learning-unavailable">Walk me through this file and Ask about one section work on whole files. To use them, right-click the file and choose Explain file with AI.</p>}

      {target.kind === "file" && walkthrough?.sections.length ? (
        <details>
          <summary data-help="Ask a question about one part of this file. You can ask up to 3 questions in a row about the same part."><MessageCircleQuestion size={14} /> Ask about one section <ChevronDown size={13} /></summary>
          <div className="ai-learning-body">
            <label className="ai-learning-field" data-help="Choose the part of the file to ask about. Changing it starts a new conversation and clears the answers below. It sends nothing.">
              Section
              <select value={followSection} disabled={followBusy} onChange={(event) => changeFollowSection(event.target.value)}>
                {walkthrough.sections.map((section) => <option key={section.id} value={section.id}>{section.title}</option>)}
              </select>
            </label>
            {followAnswers.map((answer) => (
              <div className="ai-follow-answer" key={`${answer.conversationId}-${answer.turn}`}>
                <small>Question {answer.turn} of {answer.turn + answer.remainingTurns}</small>
                <AiMarkdown text={answer.answer} />
              </div>
            ))}
            <label className="ai-learning-field" data-help="Type your question, up to 600 characters. Editing it clears the size estimate. Prepare question sends nothing; Ask (sends now) sends it.">
              Question
              <textarea
                value={followQuestion}
                maxLength={600}
                rows={3}
                onChange={(event) => { setFollowQuestion(event.target.value); setFollowPreview(null); }}
              />
            </label>
            {followError ? <p className="ai-blocked">{followError}</p> : null}
            {followPreview ? <>{costLine(followPreview.estTokens, config, destination)}<AiUsageMeter projectedInputTokens={followPreview.estTokens} projectedOutputTokens={900} providerMode={config.mode} /></> : null}
            <div className="ai-learning-actions">
              <button type="button" className="action-button subtle" disabled={!followQuestion.trim() || followBusy || followAnswers.at(-1)?.remainingTurns === 0} onClick={() => void previewFollowUp()}
                data-help="Checks this part of the file for private content and estimates the size, without contacting your AI. Needs a question and a question left. It isn't the exact request.">Prepare question</button>
              <button type="button" className="secondary-button" disabled={!canSend || !followPreview || followBusy} onClick={() => void sendFollowUp()}
                data-help="Sends this part of the file, your question and the earlier answers in this conversation to your AI now. Needs Prepare question first. Up to 3 questions; the file isn't edited.">
                {followBusy ? <Loader2 className="ai-spin" size={14} /> : <MessageCircleQuestion size={14} />} Ask (sends now)
              </button>
            </div>
          </div>
        </details>
      ) : target.kind === "file" ? <p className="muted ai-learning-unavailable">To ask about one part of this file, open Walk me through this file first.</p> : null}

      <details onToggle={(event) => { if (event.currentTarget.open) void loadGlossary(); }}>
        <summary data-help="Opens your word list. It's kept on this PC, shared across projects, and holds built-in definitions, not your code or AI answers."><BookOpen size={14} /> Personal glossary <ChevronDown size={13} /></summary>
        <div className="ai-learning-body">
          {glossaryBusy && !glossary ? <Loader2 className="ai-spin" size={15} /> : null}
          {glossaryError ? <p className="ai-blocked">{glossaryError}</p> : null}
          {glossary ? (
            <>
              <label className="ai-learning-toggle" data-help="Turns the word list on or off. It sends nothing to AI and never saves your code or AI answers.">
                <input type="checkbox" checked={glossary.enabled} onChange={() => void toggleGlossary()} />
                Remember words on this PC
              </label>
              {suggestedTerms.length > 0 ? (
                <div className="ai-glossary-suggestions">
                  {suggestedTerms.slice(0, 12).map((entry) => <span key={entry.term} title={entry.definition} data-help={`Built-in definition: ${entry.definition}`}>{entry.term}</span>)}
                </div>
              ) : <small className="muted">None of the built-in glossary words appear in these answers yet.</small>}
              <button type="button" className="action-button subtle" disabled={!glossary.enabled || suggestedTerms.length === 0 || glossaryBusy} onClick={() => void rememberTerms()}
                data-help="Saves up to 12 of the words shown above, with their definitions, on this PC. Needs Remember words on this PC turned on. Your code and AI answers aren't saved.">Remember these words</button>
              {glossary.entries.length > 0 ? (
                <dl className="ai-glossary-list">
                  {glossary.entries.map((entry) => (
                    <div key={entry.term}><dt>{entry.term} <small>×{entry.count}</small></dt><dd>{entry.definition}</dd></div>
                  ))}
                </dl>
              ) : null}
            </>
          ) : null}
        </div>
      </details>

      {target.kind === "text" ? (
        <details onToggle={(event) => { if (event.currentTarget.open) void loadAnnotations(); }}>
          <summary data-help="Your own notes pinned to passages of this file. They're kept on this PC, and opening this sends nothing."><NotebookPen size={14} /> My notes on this file <ChevronDown size={13} /></summary>
          <div className="ai-learning-body">
            {annotationBusy && !annotationsLoaded ? <Loader2 className="ai-spin" size={15} /> : null}
            {annotationError ? <p className="ai-blocked">{annotationError}</p> : null}
            <label className="ai-learning-field" data-help="Write your own note for the selected passage, up to 2,000 characters. Typing doesn't save it or send anything to AI.">
              Note for this selection
              <textarea ref={noteTextareaRef} value={note} maxLength={2000} rows={3} onChange={(event) => setNote(event.target.value)} />
            </label>
            <button type="button" className="secondary-button" disabled={!note.trim() || annotationBusy} onClick={() => void addAnnotation()}
              data-help="Saves your note on this PC, pinned to the selected passage. The passage must appear only once in the file, and protected content is refused. Nothing is sent and the file doesn't change.">
              <NotebookPen size={14} /> Add note
            </button>
            {annotations.length > 0 ? (
              <ul className="ai-annotation-list">
                {annotations.map((annotation) => (
                  <li key={annotation.id}>
                    <div><span className={`ai-anchor-state ${annotation.anchorState}`}>{ANCHOR_STATE_LABEL[annotation.anchorState] ?? annotation.anchorState}</span><small>Lines {annotation.lineStart}–{annotation.lineEnd}</small></div>
                    <p>{annotation.note}</p>
                    {annotationDeleteId === annotation.id ? (
                      <div className="ai-annotation-delete" role="group" aria-label="Delete this note" onKeyDown={annotationConfirm.onConfirmKeyDown(cancelAnnotationDelete, annotationBusy)}>
                        <label data-help="Tick to confirm you want to delete this note for good. The passage and the file aren't touched; Delete note is the final step."><input type="checkbox" autoFocus checked={annotationDeleteAcknowledged} onChange={(event) => setAnnotationDeleteAcknowledged(event.target.checked)} /> Delete this local note permanently</label>
                        <div>
                          <button type="button" className="secondary-button compact" onClick={cancelAnnotationDelete} disabled={annotationBusy} data-help="Keeps the note and closes this confirmation. The file doesn't change.">Cancel</button>
                          <button type="button" className="danger-button compact" onClick={() => void deleteAnnotation(annotation.id)} disabled={annotationBusy || !annotationDeleteAcknowledged} data-help="Deletes this note for good. This can't be undone here, and the passage and the file aren't touched.">Delete note</button>
                        </div>
                      </div>
                    ) : <button type="button" ref={annotationConfirm.triggerRef(`a-${annotation.id}`)} className="icon-button" title="Delete note" aria-label="Delete anchored note" data-help="Asks you to confirm before deleting this note. Clicking here doesn't delete anything yet." onClick={() => { setAnnotationDeleteId(annotation.id); setAnnotationDeleteAcknowledged(false); }}><Trash2 size={13} /></button>}
                  </li>
                ))}
              </ul>
            ) : annotationsLoaded ? <small className="muted">No notes on this file yet.</small> : null}
          </div>
        </details>
      ) : <p className="muted ai-learning-unavailable">To add your own note, select text in the file, right-click it and choose Explain selected text with AI.</p>}
    </div>
  );
});
