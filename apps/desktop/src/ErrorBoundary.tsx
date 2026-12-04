import { Component, useEffect, useRef, useState, useSyncExternalStore, type ErrorInfo, type ReactNode } from "react";
import { hasPendingFileWrites, pendingFileWritesSummary, subscribeEditLifecycle } from "./editLifecycle";
import { getFileDraftSnapshot, subscribeFileDrafts } from "./fileDraftStore";
import { draftLocation, hasDraftChanges } from "./fileDrafts";
import { getValueDraftSnapshot, subscribeValueDrafts } from "./valueDrafts";
import { getViewerMirror, subscribeViewerMirror, viewerUnkeptTexts } from "./standalone/viewerRecoveryStore";
import { useDialogFocusTrap } from "./useDialogFocusTrap";
import { focusIfFocusLost } from "./useInlineConfirmFocus";

interface Props {
  children: ReactNode;
}

interface State {
  error: Error | null;
}

function ReloadConfirmation({ pendingWrite, draftCount, onCancel, onReload }: {
  /** What is being written now, named ("saving notes.md"); empty when nothing is. */ pendingWrite: string; draftCount: number; onCancel: () => void; onReload: () => void;
}) {
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onCancel);
  return <div className="dialog-backdrop" role="presentation">
    <div className="app-crash-dialog" ref={dialogRef} role="dialog" aria-modal="true" aria-labelledby="crash-reload-title" aria-describedby="crash-reload-description" onKeyDown={onDialogKeyDown}>
      <h2 id="crash-reload-title">Discard unsaved changes and reload?</h2>
      <p id="crash-reload-description">A full reload throws away {draftCount} unsaved {draftCount === 1 ? "change" : "changes"} in this window. Your files don't change. Choose Keep changes to go back and copy the text first.</p>
      {pendingWrite ? <p role="status">Code Hangar is still {pendingWrite}. Reload waits until it finishes.</p> : null}
      <div className="app-crash-dialog-actions">
        <button type="button" className="action-button" data-dialog-initial-focus onClick={onCancel}>Keep changes</button>
        <button type="button" className="action-button" disabled={pendingWrite !== ""} onClick={onReload}>Discard and reload</button>
      </div>
    </div>
  </div>;
}

/**
 * A part of the screen that failed to load. Both React.lazy and the WebView's
 * module map can retain a failed import, so remounting cannot reliably retry it,
 * even after the files are available.
 */
export function isModuleUnavailableError(error: Error): boolean {
  return /failed to fetch dynamically imported module|error loading dynamically imported module|importing a module script failed|loading (?:css )?chunk .+ failed/i.test(error.message);
}

function CrashRecovery({ error, onReopen }: { error: Error; onReopen: () => void }) {
  const moduleUnavailable = isModuleUnavailableError(error);
  // Named: "saving notes.md", never just "a file".
  const pendingWriteSummary = useSyncExternalStore(subscribeEditLifecycle, pendingFileWritesSummary, pendingFileWritesSummary);
  const pendingWrite = pendingWriteSummary !== "";
  const files = useSyncExternalStore(subscribeFileDrafts, getFileDraftSnapshot, getFileDraftSnapshot);
  const values = useSyncExternalStore(subscribeValueDrafts, getValueDraftSnapshot, getValueDraftSnapshot);
  // Viewer text not yet kept as a draft: Reopen starts the Viewer again from this copy.
  const viewer = useSyncExternalStore(subscribeViewerMirror, getViewerMirror, getViewerMirror);
  const [confirmReload, setConfirmReload] = useState(false);
  const reloadApproved = useRef(false);
  const drafts = [
    ...Object.entries(files).filter(([, draft]) => hasDraftChanges(draft)).map(([key, draft]) => ({
      key: `file:${key}`, title: draftLocation(draft).title, text: draft.text
    })),
    ...Object.values(values).flatMap((file) => file.drafts.map((draft) => ({
      key: `value:${file.projectId}:${file.nodeId}:${draft.key}`, title: `${draft.value.path} in ${file.path} (project ${file.projectId})`, text: draft.text
    }))),
    ...viewerUnkeptTexts(viewer)
  ];
  useEffect(() => {
    if (!pendingWrite && drafts.length === 0) return;
    const preventLoss = (event: BeforeUnloadEvent) => {
      if (hasPendingFileWrites() || !reloadApproved.current) { event.preventDefault(); event.returnValue = ""; }
    };
    window.addEventListener("beforeunload", preventLoss);
    return () => window.removeEventListener("beforeunload", preventLoss);
  }, [pendingWrite, drafts.length]);

  const performReload = () => {
    if (hasPendingFileWrites()) return;
    // Only the explicit confirmation authorizes draft loss. Suppress the second
    // browser-native draft prompt, but never suppress an outstanding-write guard.
    reloadApproved.current = true;
    window.location.reload();
  };
  const reload = () => {
    if (hasPendingFileWrites()) return;
    if (drafts.length > 0) setConfirmReload(true);
    else performReload();
  };
  return (
    <div className="app-crash" role="alert">
      <div className="app-crash-card">
        <strong className="app-crash-title">{moduleUnavailable ? "Part of the screen didn't load" : "Something went wrong on this screen"}</strong>
        <p className="app-crash-copy">
          This display error didn't change your files.
          {pendingWrite ? ` Code Hangar is still ${pendingWriteSummary}. Reopen and Full reload wait until it finishes.` : moduleUnavailable
            ? " This window remembers the part that failed. Once Code Hangar's files are available again, press Full reload to load them fresh."
            : " Try Reopen first."}
        </p>
        <p className="app-crash-copy">
          Your unsaved changes are still in this window. Reopen keeps them and brings back the warning before closing.
          Full reload starts fresh and loses them.
        </p>
        {moduleUnavailable ? <p className="app-crash-copy">Reopen may bring back the parts that already loaded, but it can't fix a part that failed to load. If you have unsaved changes, copy their text below before a full reload.</p> : null}
        {drafts.length > 0 ? <section aria-label="Unsaved changes you can copy">
          <p>{drafts.length} unsaved {drafts.length === 1 ? "change" : "changes"}. You can select and copy the text here before a full reload.</p>
          {drafts.map((draft) => <details key={draft.key}>
            <summary>{draft.title}</summary>
            <textarea aria-label={`Unsaved text: ${draft.title}`} readOnly rows={6} value={draft.text} />
          </details>)}
        </section> : null}
        <pre className="app-crash-detail">{error.message || String(error)}</pre>
        <div className="app-crash-actions">
          <button type="button" className="action-button" disabled={pendingWrite} onClick={() => { if (!hasPendingFileWrites()) onReopen(); }}>
            Reopen
          </button>
          <button type="button" className="action-button" disabled={pendingWrite} onClick={reload}>
            Full reload
          </button>
        </div>
        <small className="app-crash-foot">If closing Code Hangar is waiting for this screen, press Reopen. Waiting never closes the window or throws away unsaved changes.</small>
      </div>
      {confirmReload ? <ReloadConfirmation pendingWrite={pendingWriteSummary} draftCount={drafts.length} onCancel={() => setConfirmReload(false)} onReload={performReload} /> : null}
    </div>
  );
}

// Top-level safety net. Without this, any uncaught render error unmounts the
// whole React tree and leaves the user staring at a blank window (a perceived
// "crash"). Here we catch it, keep the app process alive, and offer a clean
// remount — drafts live outside this boundary, never in plaintext storage.
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  reopen = () => {
    if (hasPendingFileWrites()) return;
    this.setState({ error: null });
  };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    // Error messages can contain absolute paths or user-entered document text.
    // Keep the recovery UI, but do not copy raw values into WebView/host logs.
    void error;
    void info;
    console.error("Code Hangar caught a render error; raw details were not logged.");
  }

  render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    return <CrashRecovery error={error} onReopen={this.reopen} />;
  }
}

/**
 * The root's onCaughtError (main.tsx). React's default logs the raw error. A
 * release build logs nothing here, because the boundary that caught it already
 * logged a line without raw details in componentDidCatch. A development build
 * (`npm run dev`) logs the raw error, so a developer still gets the stack.
 *
 * The raw log sits behind `import.meta.env.DEV` itself, which a release build
 * replaces with `false`, so the minifier drops the branch and its text. That text
 * is the marker scripts/check-frontend-edition.mjs refuses in a release bundle of
 * either edition (a build made with NODE_ENV=development would keep it).
 */
export function keepCaughtErrorsOutOfLogs(error: unknown, info: unknown, dev: boolean = import.meta.env.DEV): void {
  void info;
  if (import.meta.env.DEV && dev) console.error("Code Hangar development build: raw caught error", error);
}

export const PANEL_ERROR_TITLE = "Something went wrong in this panel";
export const PANEL_CLOSE_HELP = "Closes this panel. Nothing else changes.";
/** Close on the tour's card ends the tour, like Skip (it is remembered, and a first-run tour opens the overview). */
export const TOUR_PANEL_CLOSE_HELP = "Closes the tour. You can replay it from Settings › Help & tutorials.";

function PanelErrorCard({ floating, onRetry, onShowRecovery, onClose, closeHelp }: {
  floating: boolean;
  onRetry: () => void;
  onShowRecovery: () => void;
  onClose?: () => void;
  closeHelp?: string;
}) {
  // Named: "saving notes.md", never just "a file".
  const pendingWriteSummary = useSyncExternalStore(subscribeEditLifecycle, pendingFileWritesSummary, pendingFileWritesSummary);
  const pendingWrite = pendingWriteSummary !== "";
  return (
    <section className={`panel-error${floating ? " floating" : ""}`} role="alert">
      <strong className="panel-error-title">{PANEL_ERROR_TITLE}</strong>
      <p>This display error didn&apos;t change your files. The rest of Code Hangar still works.</p>
      {pendingWrite ? <p>Code Hangar is still {pendingWriteSummary}. Try again waits until it finishes.</p> : null}
      <div className="panel-error-actions">
        {/* Focus that fell to the page when the panel broke lands on Try again, or on
            Show recovery screen while Try again is off (a disabled button can't take
            focus); focus elsewhere stays. */}
        <button type="button" className="action-button" ref={pendingWrite ? undefined : focusIfFocusLost} disabled={pendingWrite} data-help="Shows this panel again. Your unsaved changes are kept." onClick={onRetry}>
          Try again
        </button>
        <button type="button" className="secondary-button" ref={pendingWrite ? focusIfFocusLost : undefined} data-help="Opens the full recovery screen. Your unsaved changes are listed there to copy." onClick={onShowRecovery}>
          Show recovery screen
        </button>
        {onClose ? (
          <button type="button" className="secondary-button" data-help={closeHelp ?? PANEL_CLOSE_HELP} onClick={onClose}>
            Close
          </button>
        ) : null}
      </div>
    </section>
  );
}

interface PanelProps {
  children: ReactNode;
  /** A new key (another project, tab, file or tool) clears this panel's error by itself. */
  resetKey?: string;
  /** A layer over the window (the tour, the floating AI panel) rather than a pane. */
  floating?: boolean;
  onClose?: () => void;
  /** What Close does, when it does more than close the panel. */
  closeHelp?: string;
}

interface PanelState {
  error: Error | null;
  /** Show recovery screen: hand the error to the window-level boundary. */
  escalate: boolean;
  seenResetKey: string | undefined;
}

/**
 * One panel's safety net (UI-8): a render error in one pane or layer shows a
 * small card there and leaves the rest of the window running. The window-level
 * ErrorBoundary in main.tsx stays as the last resort. With no error it renders
 * its children directly, so the DOM and every pane CSS rule stay as they are.
 */
export class PanelBoundary extends Component<PanelProps, PanelState> {
  state: PanelState = { error: null, escalate: false, seenResetKey: this.props.resetKey };

  static getDerivedStateFromError(error: Error): Partial<PanelState> {
    return { error };
  }

  static getDerivedStateFromProps(props: PanelProps, state: PanelState): Partial<PanelState> | null {
    return props.resetKey !== state.seenResetKey ? { error: null, escalate: false, seenResetKey: props.resetKey } : null;
  }

  retry = () => {
    if (hasPendingFileWrites()) return;
    this.setState({ error: null });
  };

  showRecovery = () => {
    this.setState({ escalate: true });
  };

  componentDidCatch(error: Error, info: ErrorInfo) {
    // Same rule as the window-level boundary: no raw values in WebView/host logs.
    void error;
    void info;
    console.error("Code Hangar caught a render error in one panel; raw details were not logged.");
  }

  render() {
    const { error, escalate } = this.state;
    if (!error) return this.props.children;
    // A part that failed to load can't be fixed by trying again, and the person
    // can ask for the full recovery screen: the window-level screen lists every
    // unsaved change to copy and offers Reopen and Full reload.
    if (escalate || isModuleUnavailableError(error)) throw error;
    return (
      <PanelErrorCard
        floating={Boolean(this.props.floating)}
        onRetry={this.retry}
        onShowRecovery={this.showRecovery}
        onClose={this.props.onClose}
        closeHelp={this.props.closeHelp}
      />
    );
  }
}
