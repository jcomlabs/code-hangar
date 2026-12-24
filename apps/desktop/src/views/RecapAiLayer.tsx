import { memo, useEffect, useRef, useState } from "react";
import type { RefObject } from "react";
import { AlertTriangle, BookOpen, ChevronDown, ChevronUp, Sparkles } from "lucide-react";

import { requestAiSetup } from "../aiTasks";
import { ANSWER_ABOUT_EARLIER_CHANGES, recapPickShown, type RecapAiMode, type RecapPick } from "../recapAiPick";
import { useRunningTask } from "../runningTasks";
import { connectorApi } from "../connectorApi";
import type { AiExplainPreview, AiProviderMode, RecapAiSourceMode, SessionChangeSet } from "../types";
import { HelpPopover } from "../ui";
import { AiUsageMeter } from "./AiUsageMeter";
import { AI_SOURCE_OPTION, AI_SOURCE_SHORT, CODEX_OPTION } from "./aiOptionCopy";
import { RecapChangeSet } from "./RecapView";
import "./recap-ai.css";

export function parseRecapAiSections(text: string) {
  const sections: Array<{ key: string; title: string; lines: string[] }> = [];
  const titles: Record<string, string> = {
    story: "Story",
    why: "Why",
    learn: "What to learn",
    unknowns: "What it couldn't tell",
    "what-changed": "What changed",
    "how-to-read": "How to read it",
    "why-it-matters": "Why it matters",
    "be-careful": "Be careful",
    "double-check": "Double-check",
    "heads-up": "Heads-up",
    "what-looks-deliberate": "What looks deliberate"
  };
  let current: { key: string; title: string; lines: string[] } | null = null;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    const match = /^\[([a-z-]+)\]$/i.exec(line);
    if (match) {
      const key = match[1].toLowerCase();
      current = { key, title: titles[key] ?? key.replaceAll("-", " "), lines: [] };
      sections.push(current);
    } else if (line && current) {
      current.lines.push(line.replace(/^[-*]\s+/, ""));
    }
  }
  return sections.length > 0
    ? sections.filter((section) => section.lines.length > 0)
    : [{ key: "response", title: "AI answer", lines: [text.trim()].filter(Boolean) }];
}

function recapProviderLabel(mode: AiProviderMode): string {
  if (mode === "local") return AI_SOURCE_SHORT.local;
  if (mode === "api") return AI_SOURCE_OPTION.api;
  if (mode === "codex") return AI_SOURCE_OPTION.codex;
  return "Explain with AI isn't set up yet";
}

function recapDestination(mode: AiProviderMode): string {
  if (mode === "local") return "the local AI model on your PC. Stays on this PC.";
  if (mode === "api") return "your online AI service over the internet.";
  if (mode === "codex") return `${CODEX_OPTION.destination}.`;
  return "nowhere yet.";
}

export const RecapAiLayer = memo(function RecapAiLayer({
  projectId,
  sessionPaths,
  sourceMode,
  changeSet,
  checkingAgain = false,
  aiPanelOpen,
  onAiPanelOpenChange
}: {
  projectId: number;
  sessionPaths: string[];
  sourceMode: RecapAiSourceMode;
  changeSet: SessionChangeSet;
  checkingAgain?: boolean;
  aiPanelOpen?: boolean;
  onAiPanelOpenChange?: (open: boolean) => void;
}) {
  // Starts as a single closed row just above the files, so the change shows first.
  // It opens only when the person opens it; What changed
  // keeps that choice for the rest of the visit (aiPanelOpen), across sources.
  const [localOpen, setLocalOpen] = useState(false);
  const open = aiPanelOpen ?? localOpen;
  const setOpen = (next: boolean) => {
    setLocalOpen(next);
    onAiPanelOpenChange?.(next);
  };
  const [providerLoaded, setProviderLoaded] = useState(false);
  const [mode, setMode] = useState<RecapAiMode>("story");
  // A pick is a file and a number: it means something only in the changes it was made in.
  const [picked, setPicked] = useState<RecapPick | null>(null);
  const { selection, mode: shownMode } = recapPickShown(picked, mode, changeSet);
  const [preview, setPreview] = useState<AiExplainPreview | null>(null);
  const [result, setResult] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Outlives the changes being read again, which clears everything else.
  const [dropped, setDropped] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [providerLabel, setProviderLabel] = useState("Checking your AI settings…");
  const [providerMode, setProviderMode] = useState<AiProviderMode>("off");
  const guideRef = useRef<HTMLElement>(null);
  // The running-tasks panel lists the request while it is on its way: Codex has its own Stop.
  useRunningTask(busy ? {
    id: `what-changed-ai:${projectId}`,
    label: "Asking your AI about what changed",
    ...(providerMode === "codex"
      ? { stop: { label: "Stop", help: "Stops the Codex answer. Text already sent can't be taken back.", run: () => connectorApi.aiCodexCancel() } }
      : { cannotStop: "An answer that's on its way can't be called back. It keeps going, and its answer shows here when it's ready." })
  } : null);

  useEffect(() => {
    let current = true;
    void connectorApi.aiProviderGet()
      .then((config) => {
        if (!current) return;
        setProviderMode(config.mode);
        setProviderLabel(recapProviderLabel(config.mode));
        setProviderLoaded(true);
      })
      .catch(() => {
        if (current) setProviderLabel("Couldn't read your AI settings");
      });
    return () => { current = false; };
  }, []);

  useEffect(() => {
    let current = true;
    setPreview(null);
    setError(null);
    setResult(null);
    // Without a preview nothing can be sent: explaining waits for the changes being read again.
    if (!open || checkingAgain) return () => { current = false; };
    const filePath = shownMode === "learn" ? selection?.filePath : undefined;
    const editIndex = shownMode === "learn" ? selection?.editIndex : undefined;
    if (shownMode === "learn" && (!filePath || editIndex == null)) {
      return () => { current = false; };
    }
    void connectorApi.aiChangeSetPreview(projectId, sessionPaths, sourceMode, filePath, editIndex)
      .then((next) => {
        if (current) setPreview(next);
      })
      .catch((reason: unknown) => {
        if (current) setError(String(reason));
      });
    return () => { current = false; };
  }, [shownMode, open, projectId, selection, sessionPaths, sourceMode, changeSet, checkingAgain]);

  // An answer that arrives after the changes were read again is about other changes than the
  // ones it would be shown with.
  const explainable = useRef<SessionChangeSet | null>(null);
  explainable.current = checkingAgain ? null : changeSet;

  async function runGuide() {
    if (!preview || preview.blocked.length > 0) return;
    setBusy(true);
    setError(null);
    setResult(null);
    setDropped(null);
    try {
      const next = shownMode === "story"
        ? await connectorApi.aiNarrateSessionChanges(projectId, sessionPaths, sourceMode, "vibe", "")
        : shownMode === "check"
          ? await connectorApi.aiReviewChangeSet(projectId, sessionPaths, sourceMode, "vibe", "")
          : selection
            ? await connectorApi.aiExplainChange(projectId, sessionPaths, sourceMode, selection.filePath, selection.editIndex, "vibe", "")
            : null;
      if (next && explainable.current === changeSet) setResult(next);
      else if (next) setDropped(ANSWER_ABOUT_EARLIER_CHANGES);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  function learnFromChange(filePath: string, editIndex: number) {
    setPicked({ filePath, editIndex, changes: changeSet });
    setMode("learn");
    setOpen(true);
    // The panel sits above the change list: bring it back into view so the next step is visible.
    requestAnimationFrame(() => guideRef.current?.scrollIntoView({ block: "nearest" }));
  }

  const guidePanel = (
      <GuidePanel
        guideRef={guideRef}
        open={open}
        mode={shownMode}
        selection={selection}
        preview={preview}
        result={result}
        error={error ?? (busy ? null : dropped)}
        busy={busy}
        providerLabel={providerLabel}
        providerMode={providerMode}
        providerOff={providerLoaded && providerMode === "off"}
        onToggle={() => setOpen(!open)}
        onMode={(next) => { setMode(next); setDropped(null); if (next !== "learn") setPicked(null); }}
        onRun={() => void runGuide()}
      />
  );

  return (
    <>
      <RecapChangeSet
        changeSet={changeSet}
        aiPanel={guidePanel}
        renderEditAction={(filePath, editIndex) => (
          <button type="button" className="secondary-button compact recap-explain-edit" title="Pick this change for Explain with AI" data-help="Picks this change in the This edit tab above. Nothing is sent until you press Explain this edit (sends now) there." onClick={() => learnFromChange(filePath, editIndex)}>
            <BookOpen size={13} /> Explain this edit…
          </button>
        )}
      />
    </>
  );
});

function GuidePanel({
  guideRef,
  open,
  mode,
  selection,
  preview,
  result,
  error,
  busy,
  providerLabel,
  providerMode,
  providerOff,
  onToggle,
  onMode,
  onRun
}: {
  open: boolean;
  mode: RecapAiMode;
  selection: { filePath: string; editIndex: number } | null;
  preview: AiExplainPreview | null;
  result: string | null;
  error: string | null;
  busy: boolean;
  providerLabel: string;
  providerMode: AiProviderMode;
  providerOff: boolean;
  onToggle: () => void;
  onMode: (mode: RecapAiMode) => void;
  onRun: () => void;
  guideRef: RefObject<HTMLElement | null>;
}) {
  const labels: Record<RecapAiMode, string> = { story: "Summary", learn: "This edit", check: "Review code" };
  return (
    <section ref={guideRef} className={`recap-ai-guide ${open ? "open" : ""}`}>
      <button type="button" className="recap-ai-toggle" aria-expanded={open} onClick={onToggle} data-help="Show or hide Explain with AI for these changes. Opening it sends nothing.">
        <Sparkles size={15} />
        <span><strong>Explain these changes with AI</strong><small>{providerOff ? "Off. Set it up in Settings › AI assistance." : `${providerLabel} · nothing is sent until you press a send button below`}</small></span>
        {open ? <ChevronUp size={15} /> : <ChevronDown size={15} />}
      </button>
      {open ? (
        <div className="recap-ai-body">
          <div className="recap-ai-toolbar">
            <div className="recap-ai-tabs" role="tablist" aria-label="What to ask the AI">
              {(["story", "check", "learn"] as RecapAiMode[]).map((item) => (
                <button
                  type="button"
                  role="tab"
                  aria-selected={mode === item}
                  className={mode === item ? "active" : ""}
                  disabled={item === "learn" && !selection}
                  key={item}
                  onClick={() => onMode(item)}
                  title={item === "learn" && !selection ? "Press Explain this edit… next to a change below first." : undefined}
                  data-help={item === "learn" && !selection
                    ? "Press Explain this edit… next to a change below first. Then this tab explains that one change."
                    : item === "story" ? "A plain summary of what your AI tools changed here. Choosing a tab sends nothing."
                    : item === "check" ? "A list of risks to check in these changes. Choosing a tab sends nothing."
                    : "An explanation of the one change you picked. Choosing a tab sends nothing."}
                >{labels[item]}</button>
              ))}
            </div>
            <HelpPopover title="What the AI sees" label="What will AI see?">
              <p>Only the change details on this page: what you asked your AI tools, the lines before and after, where they came from and what couldn&apos;t be read.</p>
              <p>Code Hangar checks for secrets again before sending. The answer only explains: it can&apos;t edit files, run the project or use Git.</p>
            </HelpPopover>
          </div>
          {mode === "learn" && selection ? <code className="recap-ai-selection">{selection.filePath} · change {selection.editIndex + 1}</code> : null}
          {providerMode === "off" ? (
            <div className="recap-ai-off" role="status">
              <AlertTriangle size={16} />
              <span><strong>Explain with AI isn&apos;t set up yet.</strong>The change details below work without AI.</span>
              <button type="button" className="secondary-button compact" onClick={() => requestAiSetup()} data-help="Opens Settings › AI assistance, where you choose where answers come from. Nothing is sent.">Set up Explain with AI</button>
            </div>
          ) : error ? <p className="recap-ai-error" role="alert">{error}</p> : preview?.blocked.length ? (
            <p className="recap-ai-error" role="alert">Nothing was sent. {preview.blocked.join(" ")}</p>
          ) : preview ? (
            <>
              <div className="recap-ai-send">
                <span>Sends {preview.sendChars.toLocaleString()} checked characters (about {preview.estTokens.toLocaleString()} tokens) to {recapDestination(providerMode)}</span>
                <button type="button" className="action-button compact" disabled={busy} onClick={onRun} data-help="Sends these change details to your AI right away, without the exact-request step. The answer can't change any file."><Sparkles size={14} /> {busy ? "Explaining…" : mode === "story" ? "Explain the changes (sends now)" : mode === "check" ? "List risks to check (sends now)" : "Explain this edit (sends now)"}</button>
              </div>
              <AiUsageMeter projectedInputTokens={preview.estTokens} projectedOutputTokens={mode === "learn" ? 900 : 1_200} providerMode={providerMode} />
            </>
          ) : <span className="recap-ai-preparing">Getting the change details ready…</span>}
          {result ? (
            <div className="recap-ai-result">
              {parseRecapAiSections(result).map((section) => (
                <section key={section.key} className={`recap-ai-section ${section.key}`}>
                  <strong>{section.title}</strong>
                  {section.lines.map((line, index) => <p key={`${section.key}-${index}`}>{line}</p>)}
                </section>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
