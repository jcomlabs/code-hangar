import { Suspense } from "react";
import { FolderSearch, Loader2, Radar, Search, X } from "lucide-react";
import { ADD_PROJECTS_DEEP_SCAN_ACTION, ADD_PROJECTS_SHOW_PROGRESS_ACTION, partitionInstalledApps } from "../addProjectsDialog";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import type { InstalledApp } from "../types";
import { AppSupportCatalog } from "./AppSupportCatalog";

// Loaded on demand: the Add projects dialog is only needed when it is opened,
// so it stays out of the main script (edition checker keeps that under 500 kB).
const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";

export function AddProjectsDialog({
  onClose,
  onDeepScan,
  onSearchFolder,
  onInvestigate,
  includeLoose,
  onToggleLoose,
  includeAgents,
  onToggleAgents,
  installedApps,
  installedAppsLoading,
  installedAppsError,
  wslScan,
  wslPreferencePending,
  wslPreferenceError,
  onToggleWsl,
  deepScanRunning,
  actionsBusy,
  welcome = null
}: {
  /** Set on the first launch after a start over that worked: the dialog opens with what happened. */
  welcome?: { title: string; detail: string } | null;
  onClose: () => void;
  onDeepScan: () => void;
  onSearchFolder: () => void;
  onInvestigate: () => void;
  includeLoose: boolean;
  onToggleLoose: (value: boolean) => void;
  includeAgents: boolean;
  onToggleAgents: (value: boolean) => void;
  installedApps: InstalledApp[];
  installedAppsLoading: boolean;
  installedAppsError: string | null;
  wslScan: boolean;
  wslPreferencePending: boolean;
  wslPreferenceError: string | null;
  onToggleWsl: (value: boolean) => void;
  deepScanRunning: boolean;
  actionsBusy: boolean;
}) {
  // Split the raw detect_installed_apps result: real host apps become chips, while
  // the backend's reserved WSL rows drive the WSL offer (the `wsl` summary) and the
  // per-app WSL confirmations (`wsl:<app>`, only present once the gate is on) —
  // never bogus host-app chips.
  const { hostApps, wslOffer, wslApps } = partitionInstalledApps(installedApps);
  // The backend folds the offer's name and its call-to-action detail into one label
  // ("WSL detected: N distro(s) (…). Enable WSL scanning to…"); split on the first
  // ". " so the card can show the name bold and the detail muted beneath it.
  const wslOfferSummary = wslOffer?.label ?? "";
  const wslOfferDotIndex = wslOfferSummary.indexOf(". ");
  const wslOfferTitle = wslOfferDotIndex >= 0 ? wslOfferSummary.slice(0, wslOfferDotIndex) : wslOfferSummary;
  const wslOfferDetail = wslOfferDotIndex >= 0 ? wslOfferSummary.slice(wslOfferDotIndex + 2) : "";
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap(onClose);
  const secondaryActionsBusy = actionsBusy || deepScanRunning || wslPreferencePending;
  const deepScanScope = wslScan ? "this PC and inside WSL" : "this PC";
  const deepScanTitle = deepScanRunning
    ? "Finding your projects…"
    : wslPreferencePending
      ? "Saving your WSL choice…"
    : actionsBusy
      ? "Another search is running"
      : "Find all my projects";
  const deepScanDescription = deepScanRunning
    ? "See where the search is up to."
    : wslPreferencePending
      ? "The search can start as soon as your WSL choice is saved."
    : actionsBusy
      ? "Wait for it to finish, then try again."
      : "Reads the project lists and conversations your AI apps keep on this PC. Clear matches are added for you; you choose the rest.";
  const deepScanAction = deepScanRunning
    ? ADD_PROJECTS_SHOW_PROGRESS_ACTION
    : wslPreferencePending
      ? "Saving…"
    : actionsBusy
      ? "In progress"
      : ADD_PROJECTS_DEEP_SCAN_ACTION;

  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={onClose}>
      <div ref={dialogRef} className="command-dialog add-projects-dialog" role="dialog" aria-modal="true" aria-label="Add projects" onMouseDown={(event) => event.stopPropagation()} onKeyDown={onDialogKeyDown}>
        <header className="dialog-header">
          {welcome ? (
            // After a start over that worked, this one window says so first,
            // then carries on as the usual Add projects welcome.
            <div className="add-projects-welcome" role="status">
              <strong>{welcome.title}</strong>
              <span>{welcome.detail}</span>
              <span>Bring your projects back below. Your files don't change.</span>
            </div>
          ) : (
            <div>
              <strong>Add projects</strong>
              <span>Bring in the projects your AI tools worked on. Your files don't change.</span>
            </div>
          )}
          <button className="icon-button" type="button" onClick={onClose} aria-label="Close Add projects" data-help="Close this dialog without adding or scanning anything.">
            <X size={16} />
          </button>
        </header>
        <p className="detected-apps" data-help="AI apps that left data on this PC. A folder can stay behind after you uninstall an app, so this isn't proof the app is installed.">
          {hostApps.length > 0 || wslApps.length > 0 ? (
            <>
              <span>AI apps with data on this PC</span>
              <span className="detected-app-chips" aria-label={`AI apps with data on this PC: ${[...hostApps.map((appItem) => appItem.label), ...wslApps.map((wslApp) => wslApp.badge)].join(", ")}`}>
                {hostApps.map((appItem) => (
                  <span className="detected-app-chip" key={appItem.id}>{appItem.label}</span>
                ))}
                {wslApps.map((wslApp) => (
                  <span className="detected-app-chip detected-app-chip-wsl" key={wslApp.id} title={wslApp.label}>{wslApp.badge}</span>
                ))}
              </span>
            </>
          ) : installedAppsLoading ? (
            <span className="muted">Looking for AI apps on this PC…</span>
          ) : installedAppsError ? (
            <span className="muted" role="status">Couldn't check which AI apps are on this PC. Find all my projects still looks in the usual places.</span>
          ) : (
            <span className="muted">No AI app data found. You can still use Search a folder or drive below.</span>
          )}
        </p>
        {wslOffer ? (
          <label className="wsl-offer" data-help="Code Hangar found Linux (WSL) on this PC. Turn this on only if you run AI tools inside WSL. While it's off, Code Hangar never starts WSL.">
            <input type="checkbox" checked={wslScan} disabled={wslPreferencePending} aria-busy={wslPreferencePending} onChange={(event) => onToggleWsl(event.target.checked)} />
            <span className="wsl-offer-text">
              <strong>{wslOfferTitle}</strong>
              {wslOfferDetail ? <span className="muted">{wslOfferDetail}</span> : null}
            </span>
          </label>
        ) : null}
        {wslPreferencePending ? (
          <p className="deep-scan-options-note wsl-preference-status" role="status" aria-live="polite">
            <Loader2 size={13} className="spin" aria-hidden="true" /> Saving your WSL choice…
          </p>
        ) : wslPreferenceError ? (
          <p className="scan-error" role="alert">{wslPreferenceError} No search was started.</p>
        ) : null}
        <button
          data-dialog-initial-focus
          type="button"
          className="deep-scan-cta"
          onClick={onDeepScan}
          disabled={(actionsBusy || wslPreferencePending) && !deepScanRunning}
          aria-busy={(actionsBusy || wslPreferencePending) && !deepScanRunning}
          data-help={deepScanRunning
            ? "Show the Find all my projects panel again. The search kept going while it was hidden."
            : `Checks the project lists and conversations your AI apps keep on ${deepScanScope}. Clear matches are added for you; the rest wait for you to choose. Projects you already have are left as they are.`}
        >
          <Radar size={22} />
          <span className="deep-scan-cta-text">
            <strong>{deepScanTitle}</strong>
            <span>{deepScanDescription}</span>
          </span>
          <span className="deep-scan-cta-action" aria-hidden="true">{deepScanAction}</span>
        </button>
        <div className="add-project-secondary">
          <button type="button" className="add-project-search" onClick={onSearchFolder} disabled={secondaryActionsBusy} data-help="Pick a folder or drive, even C:. Only projects inside it are listed; conversations saved elsewhere are still checked for links.">
            <Search size={18} />
            <span>
              <strong>Search a folder or drive</strong>
              <span className="muted">Only looks inside the folder or drive you pick.</span>
            </span>
          </button>
          <button type="button" className="add-project-search" onClick={onInvestigate} disabled={secondaryActionsBusy} data-help="Code Hangar scans the folder and tells you what it is, without adding it to your projects. Scanning only reads your files.">
            <FolderSearch size={18} />
            <span>
              <strong>Look at a folder without adding it</strong>
              <span className="muted">See what a folder holds, which project it belongs to and how big it is. Nothing is added.</span>
            </span>
          </button>
        </div>
        <details className="deep-scan-options-disclosure">
          <summary data-help="Choose what else Find all my projects and Search a folder or drive list. Opening this changes nothing.">Options</summary>
          <fieldset className="deep-scan-options">
            <legend>Also include</legend>
            <label data-help="Also list conversations that aren't tied to a project folder, such as quick chats and ChatGPT scratch runs.">
              <input type="checkbox" checked={includeLoose} onChange={(event) => onToggleLoose(event.target.checked)} />
              <span>AI conversations without a project</span>
            </label>
            <label data-help="Also list chats from always-on agent tools: Hermes and NemoClaw. They get their own group in the sidebar.">
              <input type="checkbox" checked={includeAgents} onChange={(event) => onToggleAgents(event.target.checked)} />
              <span>Agent chats <span className="muted">(Hermes, NemoClaw)</span></span>
            </label>
            {/* When WSL was actually found, the offer above owns this control, so the
                generic question is not rendered twice. */}
            {wslOffer ? null : (
              <label className="deep-scan-wsl-question" data-help="Turn this on only if you run AI tools inside WSL (Linux on Windows). While it's off, Code Hangar never starts WSL, so a half-set-up WSL can't cause errors.">
                <input type="checkbox" checked={wslScan} disabled={wslPreferencePending} aria-busy={wslPreferencePending} onChange={(event) => onToggleWsl(event.target.checked)} />
                <span>Also look inside <strong>WSL</strong> <span className="muted">(Linux on Windows)</span></span>
              </label>
            )}
          </fieldset>
        </details>
        <Suspense fallback={null}><AppSupportCatalog connectorBuild={connectorFrontendBuild} /></Suspense>
      </div>
    </div>
  );
}
