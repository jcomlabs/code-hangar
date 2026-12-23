import { RefreshCcw, TerminalSquare, X } from "lucide-react";
import { useEffect, useMemo, useState } from "react";

import { api } from "../api";
import { backendErrorParagraph } from "../backendMessage";
import { CLI_SHORTCUT_COPY } from "../cliShortcut";
import { cliToolMultipleNote, cliToolNameRefusal, cliToolOptionLabel } from "../cliShortcutPicker";
import type { CliShortcutState } from "../types";
import { useDialogFocusTrap } from "../useDialogFocusTrap";

/**
 * The tools one project's shortcut opens: every tool Code Hangar knows, with whether this PC has
 * it, plus any name the person typed themselves. Adding and removing only change this project's
 * list — nothing is installed, uninstalled, started or changed about the tools themselves.
 *
 * Loaded on demand, so neither edition's main bundle carries it.
 */
export function ProjectCliToolsDialog({
  projectId,
  projectName,
  initialState = null,
  onClose,
  onChanged
}: {
  projectId: number;
  projectName: string;
  /** State already read (tests and previews); otherwise the dialog reads it on open. */
  initialState?: CliShortcutState | null;
  onClose: () => void;
  /** Called with the newest state after every change, so the page behind stays in step. */
  onChanged: (state: CliShortcutState, line: string) => void;
}) {
  const [state, setState] = useState<CliShortcutState | null>(initialState);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [typed, setTyped] = useState("");
  const [looking, setLooking] = useState(initialState === null);
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onClose);

  const read = async () => {
    setLooking(true);
    try {
      const next = await api.cliShortcutState(projectId);
      setState(next);
      if (next) onChanged(next, "");
      setError(null);
    } catch (reason) {
      setError(backendErrorParagraph(reason, "look for the tools on this PC"));
    } finally {
      setLooking(false);
    }
  };

  useEffect(() => {
    if (initialState !== null) return;
    let stopped = false;
    api.cliShortcutState(projectId).then(
      (next) => {
        if (stopped) return;
        setState(next);
        setLooking(false);
      },
      (reason: unknown) => {
        if (stopped) return;
        setError(backendErrorParagraph(reason, "look for the tools on this PC"));
        setLooking(false);
      }
    );
    return () => {
      stopped = true;
    };
  }, [projectId, initialState]);

  const apply = async (work: () => Promise<CliShortcutState>) => {
    setBusy(true);
    setError(null);
    try {
      const next = await work();
      setState(next);
      onChanged(next, CLI_SHORTCUT_COPY.changed);
    } catch (reason) {
      setError(backendErrorParagraph(reason, "save the tools this project opens", { unchanged: "Nothing was changed." }));
    } finally {
      setBusy(false);
    }
  };

  const chosenIds = useMemo(() => new Set((state?.chosen ?? []).map((option) => option.id)), [state]);
  const typedRefusal = typed.trim() ? cliToolNameRefusal(typed) : null;
  const known = (state?.options ?? []).filter((option) => !option.custom);
  const custom = (state?.options ?? []).filter((option) => option.custom);
  const anyFound = (state?.options ?? []).some((option) => option.found);

  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={onClose}>
      <div
        ref={dialogRef}
        className="command-dialog reset-all-dialog project-cli-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="project-cli-title"
        aria-busy={busy || looking}
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onDialogKeyDown}
      >
        <header className="dialog-header">
          <div>
            <strong id="project-cli-title">{CLI_SHORTCUT_COPY.pickerTitle}</strong>
            <span>{projectName}</span>
          </div>
          <button className="icon-button" type="button" onClick={onClose} aria-label="Close" data-help="Close this list. Nothing was started.">
            <X size={16} />
          </button>
        </header>
        <div className="reset-all-body">
          <p className="muted">{CLI_SHORTCUT_COPY.pickerIntro}</p>
          {state && state.chosen.length > 0 ? (
            <p className="project-cli-chosen">
              <strong>{CLI_SHORTCUT_COPY.chosenTitle}:</strong>{" "}
              {state.chosen.map((option) => option.label).join(", ")}
            </p>
          ) : null}
          {looking && !state ? <p role="status">{CLI_SHORTCUT_COPY.loading}</p> : null}
          {state && !anyFound ? <p className="muted">{CLI_SHORTCUT_COPY.noneFound}</p> : null}

          <ul className="project-cli-list" aria-label={CLI_SHORTCUT_COPY.pickerTitle}>
            {[...known, ...custom].map((option) => (
              <li key={option.id}>
                <label data-help={option.path ?? (option.found ? option.label : `${option.label}: ${CLI_SHORTCUT_COPY.notFound}`)}>
                  <input
                    type="checkbox"
                    checked={chosenIds.has(option.id)}
                    disabled={busy}
                    onChange={(event) => {
                      const add = event.currentTarget.checked;
                      void apply(() => add
                        ? api.cliToolAdd(projectId, option.id)
                        : api.cliToolRemove(projectId, option.id));
                    }}
                  />
                  <span>
                    <TerminalSquare size={14} /> {cliToolOptionLabel(option)}
                    {option.custom ? <em className="muted"> · added by you</em> : null}
                  </span>
                  {option.multiple ? <em className="muted project-cli-note">{cliToolMultipleNote(option)}</em> : null}
                </label>
              </li>
            ))}
          </ul>

          <div className="project-cli-custom">
            <label htmlFor="project-cli-custom-name">{CLI_SHORTCUT_COPY.customLabel}</label>
            <div className="project-cli-custom-row">
              <input
                id="project-cli-custom-name"
                type="text"
                value={typed}
                spellCheck={false}
                autoComplete="off"
                placeholder="mytool"
                disabled={busy}
                onChange={(event) => setTyped(event.currentTarget.value)}
              />
              <button
                className="secondary-button"
                type="button"
                disabled={busy || typed.trim().length === 0 || typedRefusal !== null}
                data-help={typedRefusal ?? CLI_SHORTCUT_COPY.customHelp}
                onClick={() => void apply(async () => {
                  const next = await api.cliToolAdd(projectId, typed.trim());
                  setTyped("");
                  return next;
                })}
              >
                {CLI_SHORTCUT_COPY.customAdd}
              </button>
            </div>
            <p className="muted">{typedRefusal ?? CLI_SHORTCUT_COPY.customHelp}</p>
          </div>

          {error ? <p className="reset-all-warning" role="alert">{error}</p> : null}
        </div>
        <div className="reset-all-actions">
          <button
            type="button"
            className="secondary-button"
            disabled={busy || looking}
            data-help="Look for tools again, including one you installed since Code Hangar started."
            onClick={() => void read()}
          >
            <RefreshCcw size={14} /> {CLI_SHORTCUT_COPY.lookAgain}
          </button>
          <button type="button" className="primary-button" data-dialog-initial-focus onClick={onClose} data-help="Close this list. Nothing was started.">
            Done
          </button>
        </div>
      </div>
    </div>
  );
}

export default ProjectCliToolsDialog;
