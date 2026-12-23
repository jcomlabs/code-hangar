import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent as ReactKeyboardEvent, MouseEvent, ReactNode } from "react";
import { AlertTriangle, Info, Keyboard, Loader2, Search } from "lucide-react";
import {
  filterPaletteCommands,
  groupPaletteCommands,
  paletteEmptyMessage,
  paletteFocusIndex,
  palettePointerMayMoveFocus,
  quickOpenKeyAction,
  scrollPaletteResultIntoView,
  type PaletteCommand,
  type PaletteNavigationKey
} from "../commandPalette";
import { quickOpenSearchMessage, type QuickOpenSearchStatus } from "../projectVisibility";
import type { ProjectSummary, QuickOpenResult } from "../types";
import { displayLocalPath, quickOpenLocationLabel } from "../ui";
import { useDialogFocusTrap } from "../useDialogFocusTrap";

// The app's on-demand dialogs: Quick open (Ctrl+P), the Markdown default-app
// guide, the shared confirmation and Commands (Ctrl+K). Loaded the first time
// one opens, so the first screen doesn't carry them.

export function QuickOpenDialog({
  query,
  results,
  starterResults,
  projects,
  searchStatus,
  returnFocus,
  onQuery,
  onClose,
  onOpen
}: {
  query: string;
  results: QuickOpenResult[];
  starterResults: QuickOpenResult[];
  projects: ProjectSummary[];
  searchStatus: QuickOpenSearchStatus;
  returnFocus: HTMLElement | null;
  onQuery: (query: string) => void;
  onClose: () => void;
  onOpen: (result: QuickOpenResult) => void;
}) {
  const { dialogRef, onDialogKeyDown: onFocusTrapKeyDown } = useDialogFocusTrap(onClose, returnFocus);
  const resultRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const [activeIndex, setActiveIndex] = useState(0);
  const projectNamesById = useMemo(() => new Map(projects.map((project) => [project.id, project.name])), [projects]);
  const hasQuery = query.trim().length > 0;
  const displayResults = hasQuery ? results : starterResults;
  const resultCount = displayResults.length;
  const searchMessage = quickOpenSearchMessage(query, results.length, searchStatus);

  useEffect(() => {
    const focusedResult = resultRefs.current.findIndex((button) => button === document.activeElement);
    setActiveIndex(Math.max(0, focusedResult));
  }, [query, displayResults]);

  useLayoutEffect(() => {
    resultRefs.current.length = resultCount;
    scrollPaletteResultIntoView(resultRefs.current, activeIndex);
  }, [activeIndex, resultCount]);

  const onDialogKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      onClose();
      return;
    }
    const focusedResult = resultRefs.current.findIndex((button) => button === event.target);
    const action = quickOpenKeyAction(event.key, activeIndex, displayResults.length, focusedResult);
    if (action?.kind === "highlight") {
      event.preventDefault();
      setActiveIndex(action.index);
      if (focusedResult >= 0) resultRefs.current[action.index]?.focus({ preventScroll: true });
      return;
    }
    if (action?.kind === "open") {
      event.preventDefault();
      onOpen(displayResults[action.index]);
      return;
    }
    onFocusTrapKeyDown(event);
  };

  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={onClose}>
      <div ref={dialogRef} className="command-dialog" role="dialog" aria-modal="true" aria-label="Quick open" onMouseDown={(event) => event.stopPropagation()} onKeyDown={onDialogKeyDown}>
        <div className="dialog-input">
          <Search size={18} />
          <input data-dialog-initial-focus value={query} onChange={(event) => onQuery(event.target.value)} placeholder="Type a project or file name…" aria-label="Project or file to open" aria-describedby={searchMessage ? "quick-open-search-status" : undefined} data-help="Type part of a project name, file name or folder to jump straight to it." />
        </div>
        <div className="dialog-results" aria-busy={searchStatus === "loading"}>
          {!hasQuery && starterResults.length ? <div className="quick-open-section-label">Your projects</div> : null}
          {searchMessage ? (
            <p id="quick-open-search-status" className={`quick-open-status${searchStatus === "error" ? " error" : ""}`} role="status" aria-live="polite">
              {searchStatus === "loading" ? <Loader2 className="spin" size={15} /> : null}
              <span>{searchMessage}</span>
            </p>
          ) : null}
          {!hasQuery && starterResults.length === 0 ? <p className="muted result-empty">No projects yet. Use Add projects to find them.</p> : null}
          {displayResults.map((result, index) => (
            (() => {
              const projectName = projectNamesById.get(result.projectId);
              const isProjectResult = result.itemKind === "project";
              const resultPath = displayLocalPath(result.path);
              const fullDetailLabel = isProjectResult
                ? `Project folder · ${resultPath}`
                : quickOpenLocationLabel(result.path, projectName);
              const compactDetailLabel = isProjectResult
                ? `Project folder · ${quickOpenLocationLabel(result.path, null, { compactLocalPaths: true })}`
                : quickOpenLocationLabel(result.path, projectName, { compactLocalPaths: true });
              return (
                <button
                  ref={(element) => {
                    resultRefs.current[index] = element;
                  }}
                  className={index === activeIndex ? "active" : undefined}
                  key={`${result.itemKind}-${result.projectId}-${result.nodeId}`}
                  type="button"
                  aria-current={index === activeIndex ? "true" : undefined}
                  data-help={isProjectResult ? `Open the project ${result.label}. Folder: ${resultPath}.` : `Open ${result.label}${projectName ? ` in ${projectName}` : ""}. Opening it only reads it. Folder: ${resultPath}.`}
                  onFocus={() => setActiveIndex(index)}
                  onMouseMove={(event) => {
                    // Hover previews a choice while typing. Once Tab puts focus on
                    // a button, its highlight tracks what Enter will actually open.
                    if (!event.currentTarget.parentElement?.contains(document.activeElement)) setActiveIndex(index);
                  }}
                  onClick={() => onOpen(result)}
                >
                  <span className="quick-result-main">
                    <strong>{result.label}</strong>
                    {isProjectResult ? <span className="quick-result-project">Project</span> : projectName ? <span className="quick-result-project">{projectName}</span> : null}
                  </span>
                  <small className="quick-result-path" title={fullDetailLabel}>{compactDetailLabel}</small>
                </button>
              );
            })()
          ))}
        </div>
      </div>
    </div>
  );
}


export function ShellDefaultGuideDialog({
  busy,
  error,
  onOpenSettings,
  onDismiss
}: {
  busy: boolean;
  error: string | null;
  onOpenSettings: () => void;
  onDismiss: () => void;
}) {
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onDismiss);
  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={onDismiss}>
      <div
        ref={dialogRef}
        className="command-dialog small"
        role="dialog"
        aria-modal="true"
        aria-labelledby="markdown-default-guide-title"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onDialogKeyDown}
      >
        <header className="dialog-header">
          <div>
            <strong id="markdown-default-guide-title">Open Markdown files with Code Hangar?</strong>
            <span>Code Hangar is now in the Windows &ldquo;Open with&rdquo; list.</span>
          </div>
        </header>
        <div className="confirm-action-message primary">
          <Info size={19} />
          <p>Windows doesn&apos;t let an installer make this choice for you. If you want double-clicking <strong>.md</strong>, <strong>.markdown</strong> and <strong>.mdx</strong> files to open them here, open Default Apps and choose Code Hangar.</p>
        </div>
        {error ? <p className="scan-error">{error}</p> : null}
        <div className="confirm-action-actions">
          <button type="button" className="secondary-button" disabled={busy} onClick={onDismiss} data-help="Close this message. Windows keeps its current choice for Markdown files.">Not now</button>
          <button data-dialog-initial-focus type="button" className="primary-button" disabled={busy} onClick={onOpenSettings} data-help="Opens Windows Default Apps, where you choose. Code Hangar doesn't change the setting itself.">
            {busy ? "Opening…" : "Open Windows Default Apps"}
          </button>
        </div>
      </div>
    </div>
  );
}

export function ConfirmActionDialog({
  message,
  confirmLabel,
  cancelLabel = "Cancel",
  tone,
  acknowledgeLabel,
  extra,
  onCancel,
  onConfirm
}: {
  message: string;
  confirmLabel: string;
  cancelLabel?: string;
  tone: "primary" | "danger";
  acknowledgeLabel?: string;
  /** Shown under the message. It only informs: the tick and both buttons ignore it. */
  extra?: ReactNode;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const [acknowledged, setAcknowledged] = useState(false);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onCancel);
  // Callers should pass a sentence naming their own consequence. This
  // fallback only asks the person to confirm they read the message. A calm
  // (primary) confirmation shows the checkbox too when its caller names a
  // loss that can't be undone, such as notes erased with a project.
  const dangerCopy = acknowledgeLabel
    ?? "I've read what this will change and want to go ahead.";
  const needsAcknowledgement = tone === "danger" || Boolean(acknowledgeLabel);

  return (
    <div className="dialog-backdrop confirm-action-backdrop" role="presentation" onMouseDown={onCancel}>
      <div
        ref={dialogRef}
        className="command-dialog small confirm-action-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Confirm action"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onDialogKeyDown}
      >
        <div className={`confirm-action-message ${tone}`}>
          {tone === "danger" ? <AlertTriangle size={19} /> : <Info size={19} />}
          <p>{message}</p>
        </div>
        {extra !== undefined && extra !== null && extra !== false && extra !== "" ? <div className="confirm-action-extra">{extra}</div> : null}
        {needsAcknowledgement ? (
          <label className="confirm-action-acknowledge" data-help="Tick this to say you've read what will happen. Ticking alone changes nothing.">
            <input type="checkbox" checked={acknowledged} onChange={(event) => setAcknowledged(event.target.checked)} />
            <span>{dangerCopy}</span>
          </label>
        ) : null}
        <div className="confirm-action-actions">
          <button
            data-dialog-initial-focus
            type="button"
            className="secondary-button"
            onClick={onCancel}
            data-help="Closes this question without going ahead."
          >
            {cancelLabel}
          </button>
          <button
            type="button"
            className={tone === "danger" ? "danger-button" : "primary-button"}
            onClick={onConfirm}
            disabled={needsAcknowledgement && !acknowledged}
            data-help={needsAcknowledgement && !acknowledged ? "Tick the box above first." : undefined}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}

export function CommandDialog({
  commands,
  returnFocus,
  onClose
}: {
  commands: PaletteCommand[];
  returnFocus: HTMLElement | null;
  onClose: () => void;
}) {
  const { dialogRef, onDialogKeyDown: onFocusTrapKeyDown } = useDialogFocusTrap(onClose, returnFocus);
  const pointerFocusReadyRef = useRef(false);
  const [query, setQuery] = useState("");
  const matches = filterPaletteCommands(commands, query);
  const groups = groupPaletteCommands(matches);
  // Enter from the search field runs the first match, so the common case is
  // type-three-letters-and-go without ever leaving the keyboard.
  const bestMatch = matches.find((command) => !command.disabled) ?? null;

  useEffect(() => {
    const pointerFocusTimer = window.setTimeout(() => {
      pointerFocusReadyRef.current = true;
    }, 200);
    return () => {
      window.clearTimeout(pointerFocusTimer);
    };
  }, []);

  const onDialogKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const focusable = Array.from(dialogRef.current?.querySelectorAll<HTMLElement>("button:not(:disabled), input") ?? []);
    if (focusable.length === 0) return;
    const currentIndex = focusable.indexOf(document.activeElement as HTMLElement);
    if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
      // Home/End inside the search field belong to the text, not the list.
      const editingText = document.activeElement instanceof HTMLInputElement && (event.key === "Home" || event.key === "End");
      if (!editingText) {
        event.preventDefault();
        const nextIndex = paletteFocusIndex(currentIndex, focusable.length, event.key as PaletteNavigationKey);
        focusable[nextIndex]?.focus();
        return;
      }
    }
    onFocusTrapKeyDown(event);
  };

  const onDialogMouseMove = (event: MouseEvent<HTMLDivElement>) => {
    if (!palettePointerMayMoveFocus(pointerFocusReadyRef.current, event.movementX, event.movementY)) return;
    const command = (event.target as HTMLElement).closest<HTMLButtonElement>("button:not(:disabled)");
    if (command && command !== document.activeElement && dialogRef.current?.contains(command)) {
      command.focus();
    }
  };

  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={onClose}>
      <div ref={dialogRef} className="command-dialog small" role="dialog" aria-modal="true" aria-label="Commands" onMouseDown={(event) => event.stopPropagation()} onMouseMove={onDialogMouseMove} onKeyDown={onDialogKeyDown}>
        <div className="command-search">
          <Search size={15} aria-hidden="true" />
          <input
            type="text"
            autoFocus
            value={query}
            placeholder="Type what you want to do…"
            aria-label="Search commands"
            spellCheck={false}
            data-help="Type a few words to find a command, in any order. Enter runs the first match."
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && bestMatch) {
                event.preventDefault();
                bestMatch.run();
              }
            }}
          />
        </div>
        <div className="command-results">
          {groups.length === 0 ? (
            <p className="command-empty" role="status">{paletteEmptyMessage(query)}</p>
          ) : (
            groups.map((group) => (
              <div key={group.group}>
                <div className="command-group-head">{group.group}</div>
                {group.commands.map((command) => (
                  <button
                    key={command.id}
                    type="button"
                    className="command-row"
                    disabled={command.disabled}
                    data-best={command === bestMatch ? "true" : undefined}
                    data-help={command.hint}
                    onClick={command.run}
                  >
                    <span>{command.label}</span>
                    {command.contextLabel ? <small className="command-context-pill">{command.contextLabel}</small> : null}
                    {command.shortcut ? <kbd>{command.shortcut}</kbd> : null}
                  </button>
                ))}
              </div>
            ))
          )}
        </div>
        <div className="shortcut-panel" aria-label="Keyboard shortcuts">
          <div className="shortcut-heading"><Keyboard size={15} />Keyboard shortcuts</div>
          <div><span>Quick open</span><kbd>Ctrl+P</kbd></div>
          <div><span>Commands</span><kbd>Ctrl+K</kbd></div>
          <div><span>Back / Forward</span><kbd>Alt+Left</kbd><kbd>Alt+Right</kbd></div>
        </div>
      </div>
    </div>
  );
}
