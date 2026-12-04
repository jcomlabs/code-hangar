import { FinalRemovalRequestNotice } from "./FinalRemovalRequestNotice";
import { AiPurgeCard, isAiPurgeRequest } from "./AiPurgeCard";
import { AiKeyEntryCard } from "./AiKeyEntryCard";
import { StartOverWaitingCard } from "./StartOverWaitingCard";
import { KeptNotesCard } from "./KeptNotesCard";
import { ViewerVersionsCard } from "./ViewerVersionsCard";
import { ProjectVersionsCard } from "./ProjectVersionsCard";
import { AlertTriangle, Bot, Copy, Download, FolderPlus, KeyRound, PlayCircle, Plug, RotateCcw, Shield, ShieldCheck } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode, Ref } from "react";
import { api } from "../api";
import { backendErrorLine } from "../backendMessage";
import { AI_REQUESTS_CHANGED_EVENT } from "../aiTasks";
import { openRunningTasks, RUNNING_TASKS_POINTER } from "../runningTasks";
import { browserConnectorAcceptanceScenario } from "../connectorAcceptance";
import { ConceptHelp } from "../BeginnerHelp";
import { AiAppHistory, AiHiddenNoticesSwitch } from "./AiAppHistory";
import { SCAN_TOTALS_HELP, scanProgressParts } from "../scanProgress";
import type {
  AgentActionRequest,
  AiPrivateGrant,
  AiRequestSettings,
  ResolveInputs,
  AutomationActivityEntry,
  AutomationAgentSummary,
  AutomationCliPairing,
  AutomationCredential,
  AutomationStatus,
  ConnectedAppStatus,
  ProjectSummary,
  ProtectedZone,
  ScanRoot,
  ScanStatus
} from "../types";
import type { StartupPreferences } from "../workspaceRoute";
import { SectionTitle, SuccessPulse, displayLocalPath } from "../ui";
import { Term } from "../Term";
import { CONNECTOR_TERM_HELP } from "./connectorTermHelp";
import { useInlineConfirmFocus } from "../useInlineConfirmFocus";
import { PendingShrinkLine, SHRINK_PENDING_CHANGED_EVENT, SHRINK_PENDING_WITHDRAWN } from "../shrinkSuggestion";

const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";
const connectorApiLoader = connectorFrontendBuild
  ? () => import("../connectorApi").then((module) => module.connectorApi)
  : null;

async function requireConnectorApi() {
  if (!connectorApiLoader) {
    throw new Error("This version of Code Hangar doesn't include this feature.");
  }
  return connectorApiLoader();
}

function ConnectorRehearsalNotice() {
  if (!import.meta.env.DEV || !browserConnectorAcceptanceScenario()) return null;
  return <p className="callout" role="status">Practice mode: the connections and access keys here are simulated. No app settings, files or permissions change. Reload this tab to start again.</p>;
}

export type IntegrationAvailabilityState = "loading" | "error" | "not-compiled" | "ready";

export function automationIntegrationAvailabilityState(
  status: Pick<AutomationStatus, "enabled"> | null,
  error: string | null
): IntegrationAvailabilityState {
  if (status?.enabled) return "ready";
  if (status) return "not-compiled";
  return error ? "error" : "loading";
}

export function connectedAppsIntegrationAvailabilityState(
  loaded: boolean,
  loadError: string | null,
  hostCount: number
): IntegrationAvailabilityState {
  if (!loaded) return "loading";
  if (loadError) return "error";
  return hostCount > 0 ? "ready" : "not-compiled";
}

function IntegrationAvailabilityPanel({
  title,
  icon,
  state,
  error,
  loadingMessage,
  notCompiledMessage,
  onRetry
}: {
  title: string;
  icon: ReactNode;
  state: Exclude<IntegrationAvailabilityState, "ready">;
  error?: string | null;
  loadingMessage: string;
  notCompiledMessage: string;
  onRetry: () => void;
}) {
  const heading = state === "loading"
    ? "Checking what this version includes…"
    : state === "error"
      ? "Couldn't check this feature"
      : "Not included in this version";
  const message = state === "loading"
    ? loadingMessage
    : state === "error"
      ? error ?? "Code Hangar couldn't read this feature's status."
      : notCompiledMessage;
  return (
    <section className="pane-section compact integration-availability" aria-busy={state === "loading"}>
      <SectionTitle icon={icon} label={title} />
      <div
        className={`dashboard-card integration-availability-card ${state === "error" ? "warning-card" : ""}`}
        data-state={state}
        role={state === "error" ? "alert" : "status"}
        aria-live="polite"
      >
        <h3>{heading}</h3>
        <p>{message}</p>
        {state === "error" ? (
          <button className="secondary-button" type="button" onClick={onRetry} data-help="Checks again whether this version of Code Hangar includes this feature. Nothing is sent anywhere.">Retry status check</button>
        ) : null}
      </div>
    </section>
  );
}

export type ScanRootFilter = "all" | "enabled" | "disabled";
export const SCAN_ROOT_PREVIEW_LIMIT = 5;

export interface ScanRootPreview {
  roots: ScanRoot[];
  hiddenCount: number;
  compacted: boolean;
}

export function summarizeScanRoots(roots: ScanRoot[]) {
  const enabled = roots.filter((root) => root.enabled).length;
  return {
    total: roots.length,
    enabled,
    disabled: roots.length - enabled
  };
}

export function filterScanRoots(roots: ScanRoot[], query: string, filter: ScanRootFilter) {
  const needle = query.trim().toLocaleLowerCase();
  return roots.filter((root) => {
    if (filter === "enabled" && !root.enabled) return false;
    if (filter === "disabled" && root.enabled) return false;
    if (!needle) return true;
    return root.path.toLocaleLowerCase().includes(needle);
  });
}

export function previewScanRoots(
  roots: ScanRoot[],
  options: { expanded?: boolean; searchActive?: boolean; limit?: number } = {}
): ScanRootPreview {
  const limit = Math.max(0, Math.floor(options.limit ?? SCAN_ROOT_PREVIEW_LIMIT));
  if (options.expanded || options.searchActive || roots.length <= limit) {
    return { roots, hiddenCount: 0, compacted: false };
  }
  return {
    roots: roots.slice(0, limit),
    hiddenCount: roots.length - limit,
    compacted: true
  };
}

/**
 * The count next to Find folder and the filters: only when they narrow the list
 * ("3 of 7 match"). With nothing narrowed it repeated the total ("7 of 7") right
 * beside "Showing 5 of 7", and the two read as one number that disagreed.
 */
export function scanRootFilterCountLabel(matchedCount: number, totalCount: number): string | null {
  return matchedCount === totalCount ? null : `${matchedCount} of ${totalCount} match`;
}

export function scanRootListSummaryLabel(preview: ScanRootPreview, matchedCount: number): string {
  const shown = preview.roots.length;
  return preview.compacted ? `Showing ${shown} of ${matchedCount}` : `${shown} ${shown === 1 ? "folder" : "folders"}`;
}

export type ProtectionVisibilityMode = "locked" | "reveal" | "auto";

export function protectionVisibilityMode(
  allowSensitiveReveal: boolean,
  relaxNonStrongPreview: boolean
): ProtectionVisibilityMode {
  if (!allowSensitiveReveal) return "locked";
  return relaxNonStrongPreview ? "auto" : "reveal";
}

export function protectionVisibilityFlags(mode: ProtectionVisibilityMode) {
  return {
    allowSensitiveReveal: mode !== "locked",
    relaxNonStrongPreview: mode === "auto"
  };
}

/**
 * Built-in protection rules are stored as globs (hangar-db insert_default_zones).
 * People read them as plain examples; an unknown shape falls back to the raw rule.
 */
export function protectedZoneRuleLabel(pattern: string): string {
  const folder = /^\*\*\/([^*/]+)\/\*\*$/.exec(pattern);
  if (folder) return `Anything inside a ${folder[1]} folder`;
  const contains = /^\*\*\/\*([^*/]+)\*$/.exec(pattern);
  if (contains) return `Any file with “${contains[1]}” in its name`;
  const named = /^\*\*\/([^*/]+)$/.exec(pattern);
  if (named) return `Any file named ${named[1]}`;
  return pattern;
}

/**
 * Only files inside a .ssh folder are never shown (hangar-protect
 * is_strong_protected_path). Every other built-in rule hides contents until
 * the person chooses to show them. Level ids stay as they are; this only maps
 * them to words.
 */
export function protectedZoneLevelLabel(zone: Pick<ProtectedZone, "pattern" | "level">): string {
  if (/(^|\/)\.ssh(\/|$)/i.test(zone.pattern)) return "Never shown";
  if (zone.level === "no_preview") return "Can be shown if you allow it";
  if (zone.level === "protected") return "Contents hidden";
  return zone.level;
}

/** Plain scan step names. "Done" only once the job itself reports completed. */
export function scanPhaseLabel(status: Pick<ScanStatus, "state" | "scanPhase">): string {
  if (status.state === "completed") return "Done";
  if (status.state === "cancelling" || status.scanPhase === "cancelling") return "Stopping…";
  if (status.state === "cancelled") return "Stopped. What was already read is kept";
  if (status.state === "failed") return "Didn't finish";
  if (status.state === "unknown") return "Not known yet";
  if (status.state === "partial" || status.scanPhase === "partial") return "Not fully scanned";
  switch (status.scanPhase) {
    case "estimating":
      return "Counting files…";
    case "scanning":
      return "Reading files…";
    case "persisting":
      return "Saving results…";
    case "finalizing":
      return "Adding up folder sizes…";
    default:
      return "Scanning…";
  }
}

export function SettingsAppearanceView({
  fontSize,
  setFontSize,
  density,
  setDensity,
  contrast,
  setContrast,
  reduceMotion,
  setReduceMotion,
  themeMode,
  setThemeMode,
  showTopbarNav,
  setShowTopbarNav,
  showAllProjectPaths,
  setShowAllProjectPaths,
  searchIncludeCode,
  setSearchIncludeCode,
  demosVisible,
  demoVisibilityAutomatic,
  setDemosVisible,
  startupPreferences,
  setStartupPreferences,
  replayTour,
  replayTourRef,
  resetLayout
}: {
  fontSize: "compact" | "comfortable" | "large" | "xlarge";
  setFontSize: (value: "compact" | "comfortable" | "large" | "xlarge") => void;
  density: "compact" | "comfortable" | "spacious";
  setDensity: (value: "compact" | "comfortable" | "spacious") => void;
  contrast: "standard" | "high";
  setContrast: (value: "standard" | "high") => void;
  reduceMotion: boolean;
  setReduceMotion: (value: boolean) => void;
  /** The same theme the Light/Dark switch in the top bar changes. */
  themeMode: "light" | "oled";
  setThemeMode: (value: "light" | "oled") => void;
  showTopbarNav: boolean;
  setShowTopbarNav: (value: boolean) => void;
  showAllProjectPaths: boolean;
  setShowAllProjectPaths: (value: boolean) => void;
  searchIncludeCode: boolean;
  setSearchIncludeCode: (value: boolean) => void;
  demosVisible: boolean;
  demoVisibilityAutomatic: boolean;
  setDemosVisible: (value: boolean) => void;
  startupPreferences: StartupPreferences;
  setStartupPreferences: (value: StartupPreferences) => void;
  replayTour: () => void;
  replayTourRef?: Ref<HTMLButtonElement>;
  resetLayout: () => void;
}) {
  // Startup preferences are the one group of settings whose effect is invisible:
  // every other control here changes the app as you touch it, but "open to
  // Overview" does nothing observable until the next launch. Without a word, the
  // honest reading is that the choice was not taken. This is the pulse's case.
  const [savedStartup, setSavedStartup] = useState<{ label: string; nonce: number } | null>(null);
  const acknowledgeStartup = (label: string, next: StartupPreferences) => {
    setStartupPreferences(next);
    setSavedStartup({ label, nonce: Date.now() });
  };
  // The document choices are saved with the startup ones and acknowledged the same
  // way, beside their own heading. They apply the next time a document opens.
  const [savedDocumentOpen, setSavedDocumentOpen] = useState<{ label: string; nonce: number } | null>(null);
  const acknowledgeDocumentOpen = (label: string, next: StartupPreferences) => {
    setStartupPreferences(next);
    setSavedDocumentOpen({ label, nonce: Date.now() });
  };

  return (
    <section className="pane-section compact">
      <div className="dashboard-card" data-guide-keep-clear="" data-help="Changes how big text and spacing are everywhere in Code Hangar. Your files don't change.">
        <h3>Text and spacing</h3>
        <div className="settings-control-section">
          <span>Text size</span>
          <div className="settings-choice-grid" role="group" aria-label="Text size">
            {(["compact", "comfortable", "large", "xlarge"] as const).map((value) => (
              <button key={value} type="button" className={fontSize === value ? "active" : ""} aria-pressed={fontSize === value} data-help={fontSizeHelp(value)} onClick={() => setFontSize(value)}>
                {fontSizeLabel(value)}
              </button>
            ))}
          </div>
        </div>
        <div className="settings-control-section">
          <span>Spacing</span>
          <div className="settings-choice-grid" role="group" aria-label="Spacing">
            {(["compact", "comfortable", "spacious"] as const).map((value) => (
              <button key={value} type="button" className={density === value ? "active" : ""} aria-pressed={density === value} data-help={densityHelp(value)} onClick={() => setDensity(value)}>
                {densityLabel(value)}
              </button>
            ))}
          </div>
        </div>
      </div>
      <div className="dashboard-card" data-help="Makes text and borders stand out more, turns off most animations, or switches between light and dark. Your files don't change.">
        <h3>Contrast and motion</h3>
        <label className="toggle-row" data-help="Uses darker grey text and stronger borders. It only changes how Code Hangar looks.">
          <input type="checkbox" checked={contrast === "high"} onChange={(event) => setContrast(event.target.checked ? "high" : "standard")} />
          <span><strong>High contrast</strong><small>Makes grey text and panel borders easier to see.</small></span>
        </label>
        <label className="toggle-row" data-help="Turns off most animations in Code Hangar. Scans and other work run exactly the same.">
          <input type="checkbox" checked={reduceMotion} onChange={(event) => setReduceMotion(event.target.checked)} />
          <span><strong>Reduce motion</strong><small>Fewer animations when panels and progress bars change.</small></span>
        </label>
        <div className="settings-control-section">
          <span>Light or dark</span>
          <div className="settings-choice-grid" role="group" aria-label="Light or dark">
            {(["light", "oled"] as const).map((value) => (
              <button key={value} type="button" className={themeMode === value ? "active" : ""} aria-pressed={themeMode === value} data-help={value === "light" ? "Light backgrounds. The Light/Dark switch in the top bar does the same." : "True black backgrounds, good for OLED screens. The Light/Dark switch in the top bar does the same."} onClick={() => setThemeMode(value)}>
                {value === "light" ? "Light" : "Dark"}
              </button>
            ))}
          </div>
        </div>
      </div>
      <details className="settings-disclosure">
        <summary data-help="Shows choices for the screen Code Hangar opens on, the side panels and the top bar.">
          <span><strong>Startup and navigation</strong><small>Where Code Hangar opens and which panels show.</small></span>
        </summary>
        <div className="settings-disclosure-body">
          <h3 className="settings-saved-heading">
            On startup
            <span className="settings-saved-slot">
              {savedStartup ? (
                <SuccessPulse
                  key={savedStartup.nonce}
                  label={savedStartup.label}
                  reduceMotion={reduceMotion}
                  onDone={() => setSavedStartup(null)}
                />
              ) : null}
            </span>
          </h3>
          <div className="startup-preferences-grid">
          <label className="startup-preference-row" data-help="Choose the screen Code Hangar shows when it opens. It changes no files.">
            <span><strong>Open to</strong><small>The first screen you see when Code Hangar opens.</small></span>
            <select
              aria-label="Startup workspace"
              value={startupPreferences.destination}
              onChange={(event) => acknowledgeStartup("Start screen saved", { ...startupPreferences, destination: event.target.value as StartupPreferences["destination"] })}
            >
              <option value="overview">Overview</option>
              <option value="last-workspace">Where I left off</option>
            </select>
          </label>
          <label className="startup-preference-row" data-help="Choose whether the project list on the left is open when Code Hangar starts. It changes no files.">
            <span><strong>Project sidebar</strong><small>The list of projects and conversations on the left.</small></span>
            <select
              aria-label="Project sidebar on startup"
              value={startupPreferences.leftPane}
              onChange={(event) => acknowledgeStartup("Sidebar choice saved", { ...startupPreferences, leftPane: event.target.value as StartupPreferences["leftPane"] })}
            >
              <option value="open">Open</option>
              <option value="remember">As I left it</option>
              <option value="collapsed">Collapsed</option>
            </select>
          </label>
          <label className="startup-preference-row" data-help="Choose whether the details panel on the right is open when Code Hangar starts. It changes no files.">
            <span><strong>Details panel</strong><small>The panel on the right that shows details for what you select.</small></span>
            <select
              aria-label="Details panel on startup"
              value={startupPreferences.rightPane}
              onChange={(event) => acknowledgeStartup("Details panel choice saved", { ...startupPreferences, rightPane: event.target.value as StartupPreferences["rightPane"] })}
            >
              <option value="remember">As I left it</option>
              <option value="open">Open</option>
              <option value="collapsed">Collapsed</option>
            </select>
          </label>
          </div>
          <h3 className="settings-saved-heading">
            When you open a document
            <span className="settings-saved-slot">
              {savedDocumentOpen ? (
                <SuccessPulse
                  key={savedDocumentOpen.nonce}
                  label={savedDocumentOpen.label}
                  reduceMotion={reduceMotion}
                  onDone={() => setSavedDocumentOpen(null)}
                />
              ) : null}
            </span>
          </h3>
          <div className="startup-preferences-grid">
          <label className="startup-preference-row" data-help="Choose what happens to the project list on the left when you open a document. In a narrow window Code Hangar still hides it so the text fits.">
            <span><strong>Project sidebar</strong><small>The list of projects and conversations on the left.</small></span>
            <select
              aria-label="Project sidebar when you open a document"
              value={startupPreferences.documentSidebar}
              onChange={(event) => acknowledgeDocumentOpen("Sidebar choice saved", { ...startupPreferences, documentSidebar: event.target.value as StartupPreferences["documentSidebar"] })}
            >
              <option value="hide">Hide it to make room</option>
              <option value="keep">Leave it as it is</option>
            </select>
          </label>
          <label className="startup-preference-row" data-help="Choose what happens to the details panel on the right when you open a document. When the window is too narrow for both side bars, Code Hangar still hides it so the text fits.">
            <span><strong>Details panel</strong><small>The panel on the right that shows details for what you select.</small></span>
            <select
              aria-label="Details panel when you open a document"
              value={startupPreferences.documentDetails}
              onChange={(event) => acknowledgeDocumentOpen("Details panel choice saved", { ...startupPreferences, documentDetails: event.target.value as StartupPreferences["documentDetails"] })}
            >
              <option value="keep">Leave it as it is</option>
              <option value="close">Close it</option>
            </select>
          </label>
          </div>
          <div className="settings-control-section">
            <h3>Navigation and project list</h3>
            <label className="toggle-row" data-help="Shows Projects, Review & clean, Recovery and Settings as small icons next to the Code Hangar name. The sidebar keeps working either way.">
              <input type="checkbox" checked={showTopbarNav} onChange={(event) => setShowTopbarNav(event.target.checked)} />
              <span><strong>Show navigation icons in the top bar</strong><small>Off by default. The sidebar always has these places too.</small></span>
            </label>
            <label className="toggle-row" data-help="Shows each project's folder path under its name in the sidebar.">
              <input type="checkbox" checked={showAllProjectPaths} onChange={(event) => setShowAllProjectPaths(event.target.checked)} />
              <span><strong>Show project paths</strong><small>Off by default, so project names are easier to read.</small></span>
            </label>
          </div>
          <div className="settings-control-section">
            <h3>Search inside files</h3>
            <label className="toggle-row" data-help="When on, Search inside files also reads the code files of the projects you search, such as .ts, .py and .rs files, right when you press Search. Private and protected files, and folders such as node_modules, are never read. Reading code takes longer than searching docs, most of all in All projects.">
              <input type="checkbox" checked={searchIncludeCode} onChange={(event) => setSearchIncludeCode(event.target.checked)} />
              <span><strong>Include code files</strong><small>Off by default. Docs are searched in an instant; code is read when you search, so it takes longer.</small></span>
            </label>
          </div>
        </div>
      </details>
      <details className="settings-disclosure">
        <summary data-help="Shows the example projects switch, the welcome tour and a panel-size reset. None of these change your files.">
          <span><strong>Examples, tour and panel sizes</strong><small>None of these change your files.</small></span>
        </summary>
        <div className="settings-disclosure-body">
          <label className="toggle-row" data-help="Shows or hides the built-in example projects. Your own projects and folders aren't affected.">
            <input type="checkbox" checked={demosVisible} onChange={(event) => setDemosVisible(event.target.checked)} />
            <span>
              <strong>Show example projects</strong>
              <small>{demoVisibilityAutomatic ? "Shown automatically while you have no projects of your own." : "You chose this. Change it any time."}</small>
            </span>
          </label>
          <div className="button-row compact">
            <button ref={replayTourRef} type="button" className="tour-replay-button" onClick={replayTour} data-help="Shows the welcome tour again, using your current project or an example one. Your files don't change. Every tour and guide is also in Settings › Help & tutorials.">
              <PlayCircle size={14} /> Replay welcome tour
            </button>
            <button type="button" className="secondary-button" data-help="Puts the sidebar, details panel and file list back to their normal widths." onClick={resetLayout}>
              <RotateCcw size={14} /> Reset panel sizes
            </button>
          </div>
        </div>
      </details>
    </section>
  );
}

export function SettingsFoldersView({
  roots,
  rootIsScanning,
  startRootScan,
  toggleRoot,
  unregisterRoot,
  latestScanStatus,
  scanStatusList,
  cancelScan,
  onCompactDatabase,
  compactBusy,
  onResetAll,
  onAddProjects,
  onRefreshProjects,
  refreshBusy = false,
  onStartOverCancelled,
  startOverBlockedReason = null,
  actionError = null,
  onDismissActionError,
  detailed = false
}: {
  roots: ScanRoot[];
  rootIsScanning: (rootId: number) => boolean;
  startRootScan: (rootId: number) => void;
  toggleRoot: (root: ScanRoot) => void;
  unregisterRoot: (rootId: number) => void;
  latestScanStatus: ScanStatus | null;
  scanStatusList: ScanStatus[];
  cancelScan: (jobId: string) => void;
  onCompactDatabase: () => void;
  compactBusy: boolean;
  onResetAll: () => void;
  /** Opens the existing Add projects dialog. */
  onAddProjects?: () => void;
  /** The same background re-scan System offers ("Refresh projects now"). */
  onRefreshProjects?: () => void;
  refreshBusy?: boolean;
  /** A waiting start over was cancelled (with the message shown on the card): the list is still the current one, so reload it. */
  onStartOverCancelled?: (message: string) => void;
  /** Why Start over has to wait (a backup, move or restore is running), or null. */
  startOverBlockedReason?: string | null;
  /** Why the last folder-list, shrink or start-over action didn't run, or null. */
  actionError?: string | null;
  onDismissActionError?: () => void;
  /** Detailed view: show scan internals (step id, workers, bottleneck). */
  detailed?: boolean;
}) {
  const anyScanRunning = roots.some((root) => rootIsScanning(root.id));
  const [rootQuery, setRootQuery] = useState("");
  const [rootFilter, setRootFilter] = useState<ScanRootFilter>("all");
  const [rootsExpanded, setRootsExpanded] = useState(false);
  const rootSummary = useMemo(() => summarizeScanRoots(roots), [roots]);
  const visibleRoots = useMemo(() => filterScanRoots(roots, rootQuery, rootFilter), [roots, rootFilter, rootQuery]);
  const rootSearchActive = rootQuery.trim().length > 0;
  const rootPreview = useMemo(
    () => previewScanRoots(visibleRoots, { expanded: rootsExpanded, searchActive: rootSearchActive }),
    [rootSearchActive, rootsExpanded, visibleRoots]
  );
  const addProjectsHelp = "Opens Add projects, where Code Hangar finds projects on this PC or in a folder you pick.";
  // A shrink asked for from the suggestion waits for the next start: shown here with
  // "Don't shrink", read again when the suggestion asks for one.
  const [shrinkPending, setShrinkPending] = useState(false);
  const [shrinkWithdrawBusy, setShrinkWithdrawBusy] = useState(false);
  const [shrinkPendingNote, setShrinkPendingNote] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    const load = () => {
      api.dataFileShrinkPending()
        .then((pending) => { if (alive) setShrinkPending(pending); })
        .catch(() => undefined);
    };
    load();
    window.addEventListener(SHRINK_PENDING_CHANGED_EVENT, load);
    return () => {
      alive = false;
      window.removeEventListener(SHRINK_PENDING_CHANGED_EVENT, load);
    };
  }, []);
  const withdrawShrink = async () => {
    setShrinkWithdrawBusy(true);
    try {
      await api.dataFileShrinkWithdraw();
      setShrinkPending(false);
      setShrinkPendingNote(SHRINK_PENDING_WITHDRAWN);
    } catch (error) {
      setShrinkPendingNote(backendErrorLine(error, "cancel the scheduled shrink"));
    } finally {
      setShrinkWithdrawBusy(false);
    }
  };
  return (
    <section className="pane-section compact settings-folders-view">
      <div className="settings-root-overview" data-help="The folders Code Hangar keeps a list of. Each one is a project in the sidebar, and your files stay where they are.">
        <div className="settings-root-copy">
          <span>Your project folders</span>
          <strong>{rootSummary.total} project folder{rootSummary.total === 1 ? "" : "s"}</strong>
          <small>{rootSummary.enabled} active · {rootSummary.disabled} paused · your files stay where they are</small>
        </div>
        {onAddProjects ? (
          <button type="button" className="primary-button settings-add-projects" onClick={onAddProjects} data-help={addProjectsHelp}>
            <FolderPlus size={14} /> Add projects…
          </button>
        ) : null}
      </div>
      {actionError ? (
        <div className="dashboard-card settings-action-error" role="alert">
          <p className="scan-error">{actionError}</p>
          {onDismissActionError ? (
            <button type="button" className="secondary-button slim" onClick={onDismissActionError}>
              Dismiss
            </button>
          ) : null}
        </div>
      ) : null}
      {latestScanStatus ? (
        <div className="scan-status settings-scan-status">
          {scanStatusList.slice(-3).map((status) => (
            <div className="scan-status-row" key={status.jobId}>
              <p>{status.message}</p>
              <ScanProgressSummary status={status} detailed={detailed} />
              {["running", "cancelling"].includes(status.state) ? <button type="button" data-help="Stops this scan at the next safe point. What it already read is kept, and its numbers become at least what's shown." onClick={() => void cancelScan(status.jobId)}>Stop scan</button> : null}
              {status.error ? <small className="scan-error">{status.error}</small> : null}
            </div>
          ))}
        </div>
      ) : null}
      <div className="dashboard-card settings-maintenance-card" data-help="Re-scanning only reads your folders. Shrinking only affects Code Hangar's own data file. Neither touches your project files.">
        <h3>Keep your list up to date</h3>
        <p className="muted help-copy">Re-scan if files or sizes look out of date. After you remove projects, shrink Code Hangar's data file to free the space it used. None of this changes your project files.</p>
        <div className="root-actions">
          {onRefreshProjects ? (
            <button type="button" className="secondary-button" disabled={refreshBusy || roots.length === 0} data-help={roots.length === 0 ? "Add projects first. There's nothing to re-scan yet." : "Re-scans your active project folders in the background at Balanced speed, skipping any that are missing or empty. You can keep working."} onClick={onRefreshProjects}>
              Refresh projects now
            </button>
          ) : null}
          <button
            type="button"
            disabled={compactBusy || anyScanRunning}
            data-help={anyScanRunning ? "Wait for the running scan to finish, then shrink the data file." : "Restarts Code Hangar and frees space inside its own data file after you remove projects. It removes nothing and doesn't touch your files."}
            onClick={onCompactDatabase}
          >
            {compactBusy ? "Restarting…" : "Shrink Code Hangar's data file"}
          </button>
        </div>
        {shrinkPending ? <PendingShrinkLine busy={shrinkWithdrawBusy} onWithdraw={() => void withdrawShrink()} /> : null}
        {shrinkPendingNote ? <small role="status">{shrinkPendingNote}</small> : null}
        {anyScanRunning ? <small>A scan is running. These buttons work again when it finishes.</small> : null}
      </div>
      {roots.length === 0 ? (
        <div className="dashboard-card settings-folders-empty">
          <p>No project folders yet. Add projects and Code Hangar lists their folders here.</p>
          {onAddProjects ? (
            <button type="button" className="secondary-button" onClick={onAddProjects} data-help={addProjectsHelp}>
              <FolderPlus size={14} /> Add projects…
            </button>
          ) : null}
        </div>
      ) : null}
      {roots.length > 0 ? (
        <>
          <div className="root-list-header">
            <strong>All project folders</strong>
            <span>{scanRootListSummaryLabel(rootPreview, visibleRoots.length)}</span>
          </div>
          <div className="root-list-toolbar" data-help="Narrows the list below. It doesn't change anything.">
            <div className="root-search">
              <label htmlFor="scan-root-filter">Find folder</label>
              <input
                id="scan-root-filter"
                type="search"
                value={rootQuery}
                placeholder="Type part of a folder path…"
                onChange={(event) => setRootQuery(event.target.value)}
              />
            </div>
            <div className="root-filter-tabs" role="group" aria-label="Show folders">
              {(["all", "enabled", "disabled"] as const).map((filter) => (
                <button key={filter} type="button" className={rootFilter === filter ? "active" : ""} aria-pressed={rootFilter === filter} onClick={() => setRootFilter(filter)} data-help={rootFilterHelp(filter)}>
                  {rootFilterLabel(filter)}
                </button>
              ))}
            </div>
            {scanRootFilterCountLabel(visibleRoots.length, roots.length) ? (
              <span className="root-filter-count">{scanRootFilterCountLabel(visibleRoots.length, roots.length)}</span>
            ) : null}
          </div>
        </>
      ) : null}
      {rootsExpanded && !rootSearchActive ? (
        <button
          type="button"
          className="root-list-more"
          onClick={() => setRootsExpanded(false)}
          data-help={`Shows only the first ${SCAN_ROOT_PREVIEW_LIMIT} folders again, so the buttons above stay close.`}
        >
          Show fewer folders
        </button>
      ) : null}
      {rootPreview.roots.map((root) => {
        const scanning = rootIsScanning(root.id);
        return (
          <div className={`root-row ${root.enabled ? "" : "is-paused"}`} key={root.id} data-help={`${root.path}. These buttons change only Code Hangar's list, never your files.`}>
            <span>{root.path}{root.enabled ? null : <em className="root-state-chip">Paused</em>}</span>
            <div className="root-actions">
              <button type="button" disabled={scanning} data-help={scanning ? "This folder is being scanned right now." : `Re-scans ${root.path} now. It reads names, sizes and dates, and the text of project docs for Search inside files. It changes nothing.`} onClick={() => void startRootScan(root.id)}>Re-scan</button>
              <button
                type="button"
                disabled={root.enabled && scanning}
                data-help={root.enabled
                  ? scanning ? "Stop the scan first, then pause this folder." : `Stops future scans of ${root.path}. What Code Hangar already has stays in your list.`
                  : `Turns scanning back on for ${root.path}.`}
                onClick={() => void toggleRoot(root)}
              >
                {root.enabled ? "Pause scanning" : "Resume scanning"}
              </button>
              <button type="button" disabled={scanning} data-help={scanning ? "Stop the scan first, then remove this folder." : `Asks first, then removes ${root.path} from Code Hangar. The folder and its files stay on your PC.`} onClick={() => void unregisterRoot(root.id)}>Remove from Code Hangar…</button>
            </div>
            {scanning ? <small>Scanning now. Stop the scan before you pause or remove this folder.</small> : null}
          </div>
        );
      })}
      {rootPreview.compacted ? (
        <button
          type="button"
          className="root-list-more"
          onClick={() => setRootsExpanded(true)}
          data-help="Shows every project folder. To jump to one, type in Find folder instead."
        >
          Show all folders ({rootPreview.hiddenCount} more)
        </button>
      ) : null}
      {roots.length > 0 && visibleRoots.length === 0 ? <p className="muted result-empty">No folders match. Clear Find folder or choose All.</p> : null}
      {/* Kept notes from removed projects: listed until they come back or the person deletes them. Reloads when a folder is added, removed or scanned. */}
      <KeptNotesCard
        refreshKey={`${roots.map((root) => `${root.id}:${root.lastScannedAt ?? ""}`).join("|")}#${latestScanStatus?.jobId ?? ""}:${latestScanStatus?.state ?? ""}`}
        onAddProjects={onAddProjects}
      />
      {/* Previous versions of project files: no limit, so this shows their count and space and deletes older ones on request. */}
      <ProjectVersionsCard />
      {/* What Viewer keeps on disk (previous versions of files outside your projects), so nothing stays there that no screen shows. */}
      <ViewerVersionsCard />
      <div className="dashboard-card settings-reset-card settings-start-over-card" data-help="Start over erases Code Hangar's list and restarts. A dialog lists exactly what's erased and what's kept first.">
        <h3>Start over</h3>
        <p className="muted help-copy">Code Hangar forgets every project and restarts with the example projects. You choose whether to keep Recovery. Your project folders aren't touched.</p>
        <StartOverWaitingCard onCancelled={onStartOverCancelled} />
        <button type="button" className="danger-button" disabled={anyScanRunning || Boolean(startOverBlockedReason)} onClick={onResetAll} data-help={anyScanRunning ? `Stop the running scan or wait for it to finish first. ${RUNNING_TASKS_POINTER}` : startOverBlockedReason ? startOverBlockedReason : "Opens a dialog that lists what's erased and what's kept. Nothing happens until you confirm there."}>
          Start over…
        </button>
        {anyScanRunning || startOverBlockedReason ? (
          <button type="button" className="secondary-button" onClick={openRunningTasks} data-help="Opens the list of what Code Hangar is doing now, where each task can be stopped where that is safe. Start over is ready once the list is clear.">
            Show what&apos;s running
          </button>
        ) : null}
      </div>
    </section>
  );
}

export function SettingsDiagnosticsExportCard() {
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function exportDiagnostics() {
    setBusy(true);
    setStatus(null);
    setError(null);
    try {
      const path = await api.pickDiagnosticsPath();
      if (!path) return;
      const result = await api.diagnosticsExport(path);
      // No command can open an arbitrary folder, so say where the file went.
      setStatus(`Support file saved to ${result.path} (${Math.max(1, Math.ceil(result.bytesWritten / 1024))} KB).`);
    } catch (reason) {
      setError(`Couldn't save the support file: ${reason instanceof Error ? reason.message : String(reason)}`);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="dashboard-card settings-diagnostics-card" data-help="Saves a small file for troubleshooting. It leaves out project names, file names, paths, conversations, prompts, code, diffs, logs, addresses, keys and model settings.">
      <div className="card-title-row">
        <div>
          <h3>Support file</h3>
          <p className="muted help-copy">A small file with your version, safety settings, totals and PC specs, for whoever helps you troubleshoot.</p>
        </div>
        <button type="button" className="secondary-button" disabled={busy} onClick={() => void exportDiagnostics()} data-help="Pick where to save it. Project names, paths and file contents are always left out.">
          <Download size={14} /> {busy ? "Saving…" : "Save a support file…"}
        </button>
      </div>
      <p className="settings-diagnostics-privacy"><ShieldCheck size={14} /> Code Hangar never puts project names, paths, file contents or conversations in it.</p>
      {status ? <small className="settings-diagnostics-status" role="status">{status}</small> : null}
      {error ? <small className="scan-error" role="alert">{error}</small> : null}
    </div>
  );
}

// Glossary words from the interface wording contract, in the order you meet them:
// find and read projects, then check, back up, move, restore or delete.
const SETTINGS_GLOSSARY: ReadonlyArray<readonly [string, string]> = [
  ["Project folder", "A folder you added, or that Find projects added for you. Each one shows as a project in the sidebar."],
  ["Code Hangar's list", "Its own record of your projects and their files: names, folders, sizes and dates, plus the text of project docs for Search inside files. It's a list, not a copy of your files."],
  ["Scan", "Reading the names, sizes and dates of the files in a project folder, and the text of its project docs so Search inside files can find them. Private and protected files are skipped. A scan never runs or changes your files, and nothing leaves your PC."],
  ["AI conversation", "A chat your AI tool (Claude, Codex, Cursor…) saved on this PC. Opening it only reads it."],
  ["Project docs", "The files that explain a project, such as README, AGENTS.md and CLAUDE.md."],
  ["Link", "When one file points to another, like a Markdown link. A link is a hint, not permission to delete."],
  ["Files with no known links", "Files nothing in your projects points to, as far as Code Hangar can tell. Another program may still need them."],
  ["Forgotten projects", "Projects you've added that look left alone, for example never opened in Code Hangar. A reason to look, not to delete."],
  ["Cleanup check", "Shows what a project shares, what depends on it and what's private, before you decide anything. It changes nothing."],
  ["Backup", "A copy of the files in a folder you pick, with every copy checked. Your originals stay where they are. A backup made before a move includes private files; one made before a delete leaves them out, because they stay in the project."],
  ["Recovery folder", "A folder you choose where moved files wait. Nothing is deleted. You can restore them from Recovery. They still use space in the recovery folder."],
  ["Restore", "Moves files back from a recovery folder to where they were. Code Hangar never overwrites a file that's already there."],
  ["Delete from the project", "Review & clean deletes files in one of three ways: back up then delete, send them to the Recycle Bin, or delete them permanently with no copy. Private files stay unless you tick them for that delete; shared files always stay. Deleted files don't come to Recovery."],
  ["Recycle Bin", "Windows' own bin. You can restore files from it until it's emptied, and their space is freed only then."],
  ["Delete permanently", "Removes copies from a recovery folder for good. This can't be undone in Code Hangar. Safety archives and your backup are kept."],
  ["Safety archive", "An extra copy Code Hangar makes and tests before it deletes a file permanently. It's kept, and it still uses space."],
  ["Private file", "A file whose name or place suggests passwords or keys, such as .env. Code Hangar hides what's inside."],
  ["Protected file", `A file that matches rules built into Code Hangar. Its contents stay hidden: no preview, no search${connectorFrontendBuild ? ", never sent to AI" : ""}.`]
];

/** The plain word list. System shows it as a card; Help & tutorials shows it collapsed. */
export function SettingsGlossaryCard({ collapsible = false }: { collapsible?: boolean }) {
  const list = (
    <dl className="inspector-list settings-glossary-list">
      {SETTINGS_GLOSSARY.flatMap(([term, meaning]) => [
        <dt key={`${term}:term`}>{term}</dt>,
        <dd key={`${term}:meaning`}>{meaning}</dd>
      ])}
    </dl>
  );
  if (collapsible) {
    return (
      <details className="settings-disclosure settings-glossary">
        <summary data-help="Shows short meanings for the words you see in Code Hangar, such as project folder and recovery folder.">
          <span><strong>Words Code Hangar uses</strong><small>Short meanings for the words on screen.</small></span>
        </summary>
        <div className="settings-disclosure-body">
          <div className="dashboard-card">{list}</div>
        </div>
      </details>
    );
  }
  return (
    <div className="dashboard-card settings-glossary">
      <h3>Words Code Hangar uses</h3>
      {list}
    </div>
  );
}

function rootFilterLabel(filter: ScanRootFilter) {
  if (filter === "enabled") return "Active";
  if (filter === "disabled") return "Paused";
  return "All";
}

function rootFilterHelp(filter: ScanRootFilter) {
  if (filter === "enabled") return "Show only active project folders, the ones Code Hangar keeps scanning.";
  if (filter === "disabled") return "Show only paused project folders, the ones Code Hangar no longer scans.";
  return "Show every project folder, active and paused.";
}

function ScanProgressSummary({ status, detailed = false }: { status: ScanStatus; detailed?: boolean }) {
  const progress = scanProgressParts(status);
  const isRunning = ["running", "cancelling"].includes(status.state);
  // A finished scan stays listed here, so it says when it finished.
  const phaseLabel = status.state === "completed"
    ? `${scanPhaseLabel(status)} at ${new Date(status.updatedAtMs).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`
    : scanPhaseLabel(status);
  const plainLine = [phaseLabel, progress.countText, progress.timeText].filter(Boolean).join(" · ");
  return (
    <div className="scan-progress-summary" data-help={status.state === "completed" ? SCAN_TOTALS_HELP : "The count is exact for files already read. The total is an estimate until the scan ends, so the bar stays under 100% until then."}>
      <div className="scan-progress-track" aria-label="Scan progress">
        <span
          className={progress.percent == null && isRunning ? "scan-progress-fill indeterminate" : "scan-progress-fill"}
          style={progress.percent == null ? undefined : { width: `${progress.percent}%` }}
        />
      </div>
      <small>{plainLine}</small>
      {detailed ? (
        <small className="muted">
          {progress.detailText} · {status.indexedDocuments.toLocaleString()} files with saved text · Step: {status.scanPhase} · Parallel readers: {status.workerCount ?? "not known"} · {progress.bottleneckText}
        </small>
      ) : null}
    </div>
  );
}

export function SettingsProtectionView({
  zones,
  zoneAllowSensitiveReveal,
  zoneRelaxNonStrongPreview,
  onVisibilityChange,
  zoneShowProtectedMetadata,
  setZoneShowProtectedMetadata,
  detailed = false
}: {
  zones: ProtectedZone[];
  zoneAllowSensitiveReveal: boolean;
  zoneRelaxNonStrongPreview: boolean;
  onVisibilityChange: (allowReveal: boolean, autoShow: boolean) => void;
  zoneShowProtectedMetadata: boolean;
  setZoneShowProtectedMetadata: (value: boolean) => void;
  /** Detailed view: also show each rule's raw pattern and level id. */
  detailed?: boolean;
}) {
  const activeVisibilityMode = protectionVisibilityMode(
    zoneAllowSensitiveReveal,
    zoneRelaxNonStrongPreview
  );
  // The pill repeats the chosen option's own title, so there is one name per choice.
  const visibilityModeLabel = activeVisibilityMode === "auto"
    ? "Show allowed files automatically"
    : activeVisibilityMode === "reveal"
      ? "Let me show individual files"
      : "Keep contents hidden";
  const chooseVisibilityMode = (mode: ProtectionVisibilityMode) => {
    const next = protectionVisibilityFlags(mode);
    onVisibilityChange(next.allowSensitiveReveal, next.relaxNonStrongPreview);
  };
  const visibilityModeNote = activeVisibilityMode === "auto"
    ? "Careful: private files such as .env open straight away, passwords included. Files inside a .ssh folder stay hidden."
    : activeVisibilityMode === "reveal"
      ? "You can show one private file at a time, after you confirm. Nothing you show is saved or searched. Files inside a .ssh folder stay hidden."
      : "Recommended. You still see names, folders and sizes, but not what's inside.";

  return (
    <section className="pane-section">
      <div className="dashboard-card warning-card" data-help="Choose whether Code Hangar may show what's inside private and protected files. Nothing shown is saved or searched. Resets when you close Code Hangar.">
        <div className="protection-card-title">
          <h3>Showing what's inside private files</h3>
          <span>{visibilityModeLabel}</span>
        </div>
        <div className="protection-state-grid" role="group" aria-label="Show private file contents" data-help="Pick one. Files inside a .ssh folder are never shown, whichever you pick.">
          <button
            type="button"
            className={`protection-state-card ${activeVisibilityMode === "locked" ? "active" : ""}`}
            aria-pressed={activeVisibilityMode === "locked"}
            onClick={() => chooseVisibilityMode("locked")}
            data-help="Hides what's inside private and protected files. Their names and sizes still show. This is the safest choice."
          >
            <ShieldCheck size={15} />
            <strong>Keep contents hidden</strong>
            <span>Names, folders and sizes show. What's inside doesn't.</span>
          </button>
          <button
            type="button"
            className={`protection-state-card ${activeVisibilityMode === "reveal" ? "active" : ""}`}
            aria-pressed={activeVisibilityMode === "reveal"}
            onClick={() => chooseVisibilityMode("reveal")}
            data-help="Lets you show one private file at a time, after you confirm each one. Resets when you close Code Hangar."
          >
            <Shield size={15} />
            <strong>Let me show individual files</strong>
            <span>You choose each file. Files in .ssh stay hidden.</span>
          </button>
          <button
            type="button"
            className={`protection-state-card caution ${activeVisibilityMode === "auto" ? "active" : ""}`}
            aria-pressed={activeVisibilityMode === "auto"}
            onClick={() => chooseVisibilityMode("auto")}
            data-help="Opens private files without asking, including .env files with passwords. Resets when you close Code Hangar."
          >
            <AlertTriangle size={15} />
            <strong>Show allowed files automatically</strong>
            <span>Until you close Code Hangar. Files in .ssh stay hidden.</span>
          </button>
        </div>
        <p className={`protection-mode-note ${activeVisibilityMode === "auto" ? "caution" : ""}`} aria-live="polite">
          {visibilityModeNote}
        </p>
        <p className="muted help-copy protection-session-note">Your choice resets when you close Code Hangar.</p>
      </div>
      <div className="dashboard-card" data-help="Only changes how private files look in the file list. It never shows what's inside.">
        <h3>In the file list</h3>
        <p className="muted help-copy">Private and protected files always appear in the file list with their name and size. This only changes how they look; it never shows what's inside.</p>
        <label className="toggle-row" data-help="Adds a marker to private and protected files in the file list. It only changes how they look.">
          <input type="checkbox" checked={zoneShowProtectedMetadata} onChange={(event) => setZoneShowProtectedMetadata(event.target.checked)} />
          <span>
            <strong>Mark private files in the file list</strong>
            <small>For example .env, credentials.json or files in .git. Their contents stay hidden either way.</small>
          </span>
        </label>
      </div>
      <div className="zone-list-header">
        <strong>Built-in rules</strong>
        <span>{zones.length} rule{zones.length === 1 ? "" : "s"}</span>
      </div>
      <p className="muted help-copy zone-list-note">These rules are built into Code Hangar and can't be changed here. Matching files show their names and sizes, but not what's inside.</p>
      <div className="zone-list">
        {zones.map((zone) => {
          const rule = protectedZoneRuleLabel(zone.pattern);
          const level = protectedZoneLevelLabel(zone);
          return (
            <div className="zone-row" key={zone.id} data-help={detailed ? `${rule}: ${level}. Rule ${zone.pattern}, level ${zone.level}.` : `${rule}: ${level}.`}>
              <strong>{rule}{detailed && rule !== zone.pattern ? <code className="zone-raw-pattern">{zone.pattern}</code> : null}</strong>
              <span>{level}</span>
            </div>
          );
        })}
      </div>
    </section>
  );
}

const AUTOMATION_SCOPE_OPTIONS = [
  { id: "read_structure", label: "See project files and folders", help: "See file and folder names, sizes and dates, but not what's inside the files." },
  { id: "read_graph", label: "See file links and cleanup findings", help: "See which files link to each other, possible duplicates and files with no known links. It can't see file contents or clean anything up." },
  { id: "read_body", label: "Read file contents", help: "Read what's inside files in the chosen projects. Private and protected files stay hidden." },
  { id: "comments_read", label: "Read comments", help: "Read the comments on the chosen projects, folders and files." },
  { id: "comments_write", label: "Write its own comments", help: "Add comments and edit only its own. Let AI apps write comments must also be on. It can never change a comment you wrote." },
  { id: "build_plan", label: "Run a cleanup check", help: "Run a fresh cleanup check to see what removing files would affect. The check changes nothing." },
  { id: "execute_plan", label: "Make changes and ask to delete", help: "Only while Let AI apps make changes is on: back up, edit files (the old text is kept) and put files back, and ask you to move or delete. A move or delete never runs until you confirm it." },
  { id: "history_search", label: "Search project conversations", help: "Search the AI conversations saved for a chosen project. Results are short, and secrets are hidden." }
] as const;

export function automationPermissionLabel(permission: string): string {
  return AUTOMATION_SCOPE_OPTIONS.find((option) => option.id === permission)?.label
    ?? `Other permission (${permission})`;
}

export function automationCliProfileError(profile: string): string | null {
  if (!profile) return "Give this CLI profile a short name.";
  if (
    profile.length > 32
    || !/^[a-z][a-z0-9-]*$/.test(profile)
    || profile.endsWith("-")
    || profile.includes("--")
  ) {
    return "Use 1-32 lowercase letters, digits or single hyphens; start with a letter.";
  }
  return null;
}

// The five the owner guide pairs with: navigation, links and findings, file contents, the
// cleanup check and queueing its result. Comments and conversation search stay opt-in ticks.
const DEFAULT_CLI_SCOPES = [
  "read_structure",
  "read_graph",
  "read_body",
  "build_plan",
  "execute_plan"
];

/**
 * Pair the installed Connector CLI without ever sending its token through the
 * renderer. The native backend shows the authoritative Windows confirmation,
 * writes the credential directly to Credential Manager and returns only public
 * profile metadata.
 */
export function SettingsCliPairingView({
  status,
  agents,
  pairing,
  projects,
  busy,
  error,
  onRefresh,
  onPair,
  onRevoke,
  onForget,
  onClearPairing
}: {
  status: AutomationStatus | null;
  agents: AutomationAgentSummary[];
  pairing: AutomationCliPairing | null;
  projects: ProjectSummary[];
  busy: boolean;
  error: string | null;
  onRefresh: () => void;
  onPair: (profile: string, scopes: string[], projectIds: number[]) => void;
  onRevoke: (agentId: number) => void;
  onForget: (agentId: number) => void;
  onClearPairing: () => void;
}) {
  const [profile, setProfile] = useState("default");
  const [scopes, setScopes] = useState<string[]>(DEFAULT_CLI_SCOPES);
  const [projectIds, setProjectIds] = useState<number[]>([]);
  const resultRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!pairing || !resultRef.current) return;
    resultRef.current.scrollIntoView({ block: "center", inline: "nearest" });
    resultRef.current.focus({ preventScroll: true });
  }, [pairing]);

  const toggleScope = (scope: string) => {
    setScopes((current) => current.includes(scope) ? current.filter((item) => item !== scope) : [...current, scope]);
  };
  const toggleProject = (projectId: number) => {
    setProjectIds((current) => current.includes(projectId) ? current.filter((item) => item !== projectId) : [...current, projectId]);
  };
  const profileError = automationCliProfileError(profile);
  const expectedName = `Code Hangar CLI [${profile}]`;
  const duplicate = agents.some((agent) => agent.enabled && agent.name.toLocaleLowerCase() === expectedName.toLocaleLowerCase());
  const blockedReason = profileError
    ?? (scopes.length === 0 ? "Choose at least one thing the CLI may do." : null)
    ?? (projectIds.length === 0 ? "Choose at least one project the CLI may see." : null)
    ?? (duplicate ? `The ${profile} profile is already paired. Remove its access before pairing it again.` : null);
  const cliAgents = agents.filter((agent) => /^Code Hangar CLI \[[a-z][a-z0-9-]{0,31}\]$/.test(agent.name));
  const availability = automationIntegrationAvailabilityState(status, error);

  if (availability !== "ready" || status === null) {
    return (
      <details className="settings-disclosure settings-connector-method">
        <summary data-help="Check whether this version can pair the installed Code Hangar command line.">
          <span><strong>Use Code Hangar from the command line</strong><small>For the AI tools on this PC. They can read projects, see what a cleanup check found and place a request in Code Hangar for your review.</small></span>
        </summary>
        <div className="settings-disclosure-body settings-connector-body">
          <IntegrationAvailabilityPanel
            title="Code Hangar CLI"
            icon={<Bot size={15} />}
            state={availability === "ready" ? "error" : availability}
            error={error}
            loadingMessage="Checking whether this version can pair the Code Hangar CLI…"
            // The shared automation status carries the manual-setup wording, so the
            // CLI card always names its own feature.
            notCompiledMessage="This version of Code Hangar doesn't include CLI pairing."
            onRetry={onRefresh}
          />
        </div>
      </details>
    );
  }

  return (
    <details className="settings-disclosure settings-connector-method">
      <summary data-help="Pair the installed code-hangar command with selected projects and permissions. The access key stays in Windows Credential Manager and is never shown here.">
        <span><strong>Use Code Hangar from the command line</strong><small>For the AI tools on this PC. They can read projects, see what a cleanup check found and place a request in Code Hangar for your review.</small></span>
      </summary>
      <div className="settings-disclosure-body settings-connector-body">
        <section className="pane-section compact automation-settings">
          <ConnectorRehearsalNotice />
          <SectionTitle icon={<Bot size={15} />} label="Code Hangar CLI" trailing={<ConceptHelp concept="cliPairing" />} />
          <p className="muted help-copy">The installed <code>code-hangar</code> command talks only to Code Hangar while it is open. It can do what a connected AI app can in the projects you choose. A move or delete never runs until you confirm it in Code Hangar.</p>

          {pairing ? (
            <div ref={resultRef} tabIndex={-1} className="dashboard-card" role="status" data-help="The profile is ready. Its access key went straight into Windows Credential Manager and was never shown here.">
              <div className="card-title-row"><h3>CLI profile paired</h3><ShieldCheck size={16} /></div>
              <p><strong>{pairing.profile}</strong> can now use only the projects and permissions shown below. Start with:</p>
              <code className="path-code">code-hangar --profile {pairing.profile} whoami</code>
              <p className="muted help-copy">Then run <code>code-hangar help</code> for the fixed command list. Cleanup requests still wait in Code Hangar for you.</p>
              <button type="button" className="secondary-button slim" onClick={onClearPairing} data-help="Hides this message. The profile stays paired.">Hide this message</button>
            </div>
          ) : null}

          <div className="dashboard-card" data-help="Choose a local profile, explicit projects and the smallest permissions the AI tool needs. Windows asks you to confirm before the access key is created.">
            <h3>Pair a <Term help={CONNECTOR_TERM_HELP.cliProfile}>CLI profile</Term></h3>
            <label className="field-label" data-help="Used only to pick the matching access key on this Windows account. Lowercase letters, digits and single hyphens only.">
              Profile
              <input value={profile} maxLength={32} autoCapitalize="none" spellCheck={false} onChange={(event) => setProfile(event.target.value)} placeholder="default" />
            </label>
            <div className="automation-choice-list">
              <strong>What this CLI profile may ask Code Hangar to do</strong>
              {AUTOMATION_SCOPE_OPTIONS.map((scope) => {
                // The paired CLI calls the same actions as a connected app, so it gets the same words.
                const help = scope.help;
                return (
                  <label className="toggle-row" key={scope.id} data-help={help}>
                    <input type="checkbox" checked={scopes.includes(scope.id)} onChange={() => toggleScope(scope.id)} />
                    <span><strong>{scope.label}</strong><small>{help}</small></span>
                  </label>
                );
              })}
            </div>
            <div className="automation-choice-list project-scope-list">
              <strong>Which projects it may see</strong>
              {projects.length === 0 ? <p className="muted">Your list has no projects yet. Add one under Projects › Add projects first; the CLI can only see projects in your list.</p> : null}
              {projects.map((project) => (
                <label className="toggle-row" key={project.id} data-help={`Let this CLI profile see ${project.name}. Unticked projects stay hidden from it.`}>
                  <input type="checkbox" checked={projectIds.includes(project.id)} onChange={() => toggleProject(project.id)} />
                  <span><strong>{project.name}</strong><small>{displayLocalPath(project.path)}</small></span>
                </label>
              ))}
            </div>
            <button type="button" className="primary-button" disabled={busy || blockedReason !== null} onClick={() => onPair(profile, scopes, projectIds)} data-help={blockedReason ?? "Shows a native Windows confirmation, then stores the new access key directly in Windows Credential Manager."}>
              <ShieldCheck size={15} /> Pair CLI profile
            </button>
            {blockedReason ? <small className="muted">{blockedReason}</small> : <small className="muted">A native Windows confirmation shows the exact profile, permissions and projects before anything is created.</small>}
          </div>

          <div className="dashboard-card" data-help="Removing access stops the profile at once, including any cleanup check it ran.">
            <h3>CLI profiles on this PC</h3>
            {cliAgents.length === 0 ? <p className="muted">No CLI profiles are paired yet.</p> : cliAgents.map((agent) => (
              <div className="automation-agent-row" key={agent.id}>
                <div>
                  <strong>{agent.name}</strong>
                  <small>{agent.enabled ? agent.scopes.map(automationPermissionLabel).join(" · ") : "Access removed"}</small>
                  {agent.enabled ? <small>Sees: {projectNames(agent.projectIds, projects)}</small> : null}
                </div>
                {agent.enabled
                  ? <button type="button" className="danger-button slim" disabled={busy} onClick={() => onRevoke(agent.id)} data-help="Stops this profile at once, including any cleanup check it ran. Requests it already placed stay listed for you to review.">Remove access</button>
                  : <button type="button" className="secondary-button slim" disabled={busy} onClick={() => onForget(agent.id)} data-help="Takes this profile off the list. Its access is already removed, and its past requests stay in the activity list.">Remove from list</button>}
              </div>
            ))}
          </div>
          {error ? <p className="scan-error" role="alert">{error}</p> : null}
        </section>
      </div>
    </details>
  );
}

// Activity rows name what the tool asked for in words. Unknown method ids stay readable
// rather than hidden, so nothing a tool did disappears from the list. No approval or
// execution method is part of the CLI contract; those actions remain in the desktop.
const AUTOMATION_ACTIVITY_LABELS: Record<string, string> = {
  status: "Checked what's available",
  authenticate: "Tried to connect",
  register: "Access key created",
  register_cli_profile: "CLI profile paired",
  revoke: "Access removed",
  read_grant: "Allowed to read a file for 10 minutes",
  project_context: "Read project details",
  read_body: "Read a file's contents",
  plan_build: "Ran a cleanup check",
  cleanup_inspect: "Ran a cleanup check on one folder",
  cleanup_request_review: "Asked you to review a cleanup",
  who_am_i: "Checked its identity and permissions",
  capabilities: "Checked its available commands",
  history_search: "Searched AI conversations",
  comments_list: "Read comments",
  comments_add: "Added a comment",
  comments_edit: "Edited its own comment",
  request_comment_change: "Asked to change a comment",
  list_catalog: "Listed its projects",
  list_context_files: "Listed project docs",
  list_project_nav: "Listed files and folders",
  explain_folder: "Asked what a folder is",
  get_project_graph: "Read file links",
  node_relationships: "Read one file's links",
  list_orphan_assets: "Listed files with no known links",
  node_orphan_status: "Checked whether a file has links",
  list_duplicate_candidates: "Listed possible duplicates",
  confirm_duplicate_group: "Compared possible duplicates",
  project_git_status: "Read Git details",
  list_adapters: "Listed supported apps",
  list_my_requests: "Listed its requests",
  request_read_body: "Asked to read a file",
  request_backup_protected: "Asked to back up private files",
  request_move_to_holding: "Asked to move files to a recovery folder",
  request_permanent_delete: "Asked you to delete files for good",
  request_approved: "You approved its request",
  request_rejected: "You rejected its request",
  request_stale: "Its request was out of date",
  request_refused: "Its request was refused",
  request_failed: "Code Hangar couldn't do what it asked",
  request_add_folder: "Asked to add a folder",
  request_backup_files: "Asked to back up files",
  request_move_to_recovery: "Asked to move files to the recovery folder",
  request_delete_files: "Asked to delete files",
  request_setting_change: "Asked to change a folder setting",
  ai_request_settings: "Read the folders for AI requests",
  app_action: "Asked Code Hangar to do something",
  list_app_actions: "Checked what it can ask Code Hangar to do",
  cli_revocation_verify: "Checked that its access still works",
  appconfig_register: "Connected",
  appconfig_rotate: "Replaced its old access",
  appconfig_register_rollback: "Connecting didn't finish; its access was removed",
  appconfig_remove: "Disconnected"
};

/** The access a connected app's Connect created: the enabled one named like the app (Code Hangar names it so). */
export function connectedAgentFor(agents: readonly AutomationAgentSummary[], appLabel: string): AutomationAgentSummary | undefined {
  const name = appLabel.trim().toLowerCase();
  return agents.find((agent) => agent.enabled && agent.name.trim().toLowerCase() === name);
}

/** Plain words for a logged request. An id with no words here shows as "Other request"; the id stays in the row's tooltip. */
export function automationActivityLabel(method: string): string {
  return AUTOMATION_ACTIVITY_LABELS[method] ?? "Other request";
}

/** The row's tooltip: the full detail, plus the request id when the row only says "Other request". */
export function automationActivityTitle(entry: Pick<AutomationActivityEntry, "method" | "detail">): string {
  return AUTOMATION_ACTIVITY_LABELS[entry.method] ? entry.detail : `${entry.detail} (${entry.method})`;
}

function localTime(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString();
}

function projectNames(projectIds: number[], projects: ProjectSummary[]): string {
  const names = projectIds.map((id) => projects.find((project) => project.id === id)?.name ?? `project ${id}`);
  if (names.length === 0) return "no projects";
  return names.length <= 3 ? names.join(", ") : `${names.slice(0, 3).join(", ")} (+${names.length - 3} more)`;
}

export function SettingsAutomationView({
  status,
  agents,
  activity,
  credential,
  projects,
  currentFile,
  busy,
  error,
  onRefresh,
  onRegister,
  onRevoke,
  onForget,
  onGrantRead,
  onCopy,
  onClearCredential
}: {
  status: AutomationStatus | null;
  agents: AutomationAgentSummary[];
  activity: AutomationActivityEntry[];
  credential: AutomationCredential | null;
  projects: ProjectSummary[];
  currentFile: { nodeId: number; displayName: string } | null;
  busy: boolean;
  error: string | null;
  onRefresh: () => void;
  onRegister: (name: string, scopes: string[], projectIds: number[]) => void;
  onRevoke: (agentId: number) => void;
  onForget: (agentId: number) => void;
  onGrantRead: (agentId: number, nodeId: number) => void;
  /** `label` names what was copied, for the status line ("Access key copied."). */
  onCopy: (value: string, label?: string) => void;
  onClearCredential: () => void;
}) {
  const [name, setName] = useState("");
  const [scopes, setScopes] = useState<string[]>(["read_structure"]);
  const [projectIds, setProjectIds] = useState<number[]>([]);
  const [grantAgentId, setGrantAgentId] = useState<number | null>(null);
  const [historyAgentId, setHistoryAgentId] = useState<number | null>(null);
  const credentialCardRef = useRef<HTMLDivElement>(null);
  const actionErrorRef = useRef<HTMLParagraphElement>(null);

  useEffect(() => {
    // Results can be several screens away from the registration button. Bring
    // the existing result into view; never create or repeat an action here.
    const target = error ? actionErrorRef.current : credential ? credentialCardRef.current : null;
    if (!target) return;
    target.scrollIntoView({ block: "center", inline: "nearest" });
    target.focus({ preventScroll: true });
  }, [error, credential]);

  useEffect(() => {
    const firstEnabled = agents.find((agent) => agent.enabled)?.id ?? null;
    if (grantAgentId === null || !agents.some((agent) => agent.id === grantAgentId && agent.enabled)) {
      setGrantAgentId(firstEnabled);
    }
  }, [agents, grantAgentId]);

  const toggleScope = (scope: string) => {
    setScopes((current) => current.includes(scope) ? current.filter((item) => item !== scope) : [...current, scope]);
  };
  const toggleProject = (projectId: number) => {
    setProjectIds((current) => current.includes(projectId) ? current.filter((item) => item !== projectId) : [...current, projectId]);
  };

  const availability = automationIntegrationAvailabilityState(status, error);
  if (availability !== "ready" || status === null) {
    return (
      <IntegrationAvailabilityPanel
        title="Manual setup"
        icon={<Bot size={15} />}
        state={availability === "ready" ? "error" : availability}
        error={error}
        loadingMessage="Checking whether this version of Code Hangar includes manual tool setup…"
        notCompiledMessage={status?.message ?? "This version of Code Hangar doesn't include manual tool setup."}
        onRetry={onRefresh}
      />
    );
  }

  const createBlockedReason = !name.trim()
    ? "Give the tool a name first."
    : scopes.length === 0
      ? "Choose at least one thing it may do."
      : projectIds.length === 0
        ? "Choose at least one project it may see."
        : null;

  return (
    <section className="pane-section compact automation-settings">
      <ConnectorRehearsalNotice />
      <SectionTitle icon={<Bot size={15} />} label="Manual setup" trailing={<ConceptHelp concept="localAutomation" />} />
      <p className="muted help-copy">For AI tools that aren&apos;t in the list above: name the tool and choose what it may do, create its access key, then paste the key and the connection address into the tool. Only programs on this PC can connect.</p>
      <>
          <div className="dashboard-card" data-help="Give the tool only the permissions and projects it needs. Its access key is made on this PC and shown once.">
            <h3>1. Add the tool</h3>
            <label className="field-label" data-help="A name you'll recognise in the list below and in the activity list. Up to 80 characters.">
              Name
              <input value={name} maxLength={80} onChange={(event) => setName(event.target.value)} placeholder="For example: My coding helper" />
            </label>
            <div className="automation-choice-list">
              <strong>What this tool may do</strong>
              {AUTOMATION_SCOPE_OPTIONS.map((scope) => (
                <label className="toggle-row" key={scope.id} data-help={scope.help}>
                  <input type="checkbox" checked={scopes.includes(scope.id)} onChange={() => toggleScope(scope.id)} />
                  <span><strong>{scope.label}</strong><small>{scope.help}</small></span>
                </label>
              ))}
            </div>
            <div className="automation-choice-list project-scope-list">
              <strong>Which projects it may see</strong>
              {projects.map((project) => (
                <label className="toggle-row" key={project.id} data-help={`Let this tool see ${project.name}. Projects you don't tick stay hidden from it.`}>
                  <input type="checkbox" checked={projectIds.includes(project.id)} onChange={() => toggleProject(project.id)} />
                  <span><strong>{project.name}</strong><small>{displayLocalPath(project.path)}</small></span>
                </label>
              ))}
            </div>
            <button type="button" className="primary-button" disabled={busy || createBlockedReason !== null} onClick={() => onRegister(name, scopes, projectIds)} data-help={createBlockedReason ?? "Creates an access key for these permissions and projects only. Nothing is created online."}>
              <ShieldCheck size={15} /> Create access key
            </button>
            {createBlockedReason ? <small className="muted">{createBlockedReason}</small> : null}
          </div>

          {credential ? (
            <div ref={credentialCardRef} tabIndex={-1} className="dashboard-card warning-card" data-help="Paste both into your tool before you hide this. Code Hangar can't show the key again; if you lose it, remove this tool's access and create a new key.">
              <div className="card-title-row"><h3>2. Paste these into {credential.agent.name}</h3><KeyRound size={16} /></div>
              <p>Copy both now. The access key works like a password: it&apos;s shown only this once, and it keeps working until you remove access.</p>
              <dl className="automation-paste-list">
                <div><dt>Connection address</dt><dd><code className="path-code">{credential.endpoint}</code></dd></div>
                <div><dt>Access key</dt><dd><code className="credential-token">{credential.token}</code></dd></div>
              </dl>
              <div className="inline-actions">
                <button type="button" className="primary-button" onClick={() => onCopy(`Connection address: ${credential.endpoint}\nAccess key: ${credential.token}`, "Connection address and access key")} data-help="Copies the connection address and the access key together, one per line. Keep them private, like a password."><Copy size={14} /> Copy both</button>
                <button type="button" className="secondary-button" onClick={() => onCopy(credential.token, "Access key")} data-help="Copies only the access key. Keep it private, like a password."><Copy size={14} /> Copy access key</button>
                <button type="button" className="secondary-button" onClick={() => onCopy(credential.endpoint, "Connection address")} data-help="Copies only the connection address. It only works on this PC."><Copy size={14} /> Copy connection address</button>
                <button type="button" className="secondary-button" onClick={onClearCredential} data-help="Hides the access key once you've pasted it into your tool. It won't be shown again.">I stored it</button>
              </div>
            </div>
          ) : (
            <div className="dashboard-card" data-help="This is a private channel inside Windows, not a web address. Only programs on this PC can use it, and only with a valid access key.">
              <div className="card-title-row">
                <h3>Connection address on this PC</h3>
                <button type="button" className="icon-button" aria-label="Copy connection address" onClick={() => status.endpoint && onCopy(status.endpoint, "Connection address")} data-help="Copies the connection address. Your tool needs it together with its access key."><Copy size={15} /></button>
              </div>
              <code className="path-code">{status.endpoint}</code>
              <p className="muted help-copy">Your tool needs this address and its access key. Without a key it can only see which features are available. Technical detail: {status.protocol}.</p>
            </div>
          )}

          <div className="dashboard-card" data-help="Remove access to stop a tool using its key, including any 10-minute permission to read a file.">
            <div className="card-title-row"><h3>Tools with an access key</h3><button type="button" className="secondary-button slim" disabled={busy} onClick={onRefresh} data-help="Checks again which tools still have access and which have had it removed.">Refresh</button></div>
            {agents.length === 0 ? <p className="muted">No tools yet. Add one above.</p> : agents.map((agent) => (
              <div className="automation-agent-row" key={agent.id}>
                <div>
                  <strong>{agent.name}</strong>
                  <small>{agent.enabled ? agent.scopes.map(automationPermissionLabel).join(" · ") : "Access removed"}</small>
                  {agent.enabled ? <small>Sees: {projectNames(agent.projectIds, projects)}</small> : null}
                </div>
                <button type="button" className="secondary-button slim" aria-expanded={historyAgentId === agent.id} onClick={() => setHistoryAgentId((current) => current === agent.id ? null : agent.id)} data-help={`What ${agent.name} asked for or had Code Hangar do, newest first, and whether it was done. Never file contents or keys.`}>History</button>
                {agent.enabled ? <button type="button" className="danger-button slim" disabled={busy} onClick={() => onRevoke(agent.id)} data-help={`Stops ${agent.name} from using its access key, including any 10-minute file permissions.`}>Remove access</button> : <button type="button" className="secondary-button slim" disabled={busy} onClick={() => onForget(agent.id)} data-help={`Takes ${agent.name} off the list. Its access is already removed, and its past requests stay in the activity list.`}>Remove from list</button>}
                {historyAgentId === agent.id ? <AiAppHistory agentId={agent.id} appName={agent.name} labelFor={automationActivityLabel} /> : null}
              </div>
            ))}
          </div>

          <div className="dashboard-card" data-help="Let one tool read the file that's open for 10 minutes. Private and protected contents stay hidden.">
            <h3>Temporary access to open file</h3>
            {currentFile ? (
              <div className="automation-grant-row">
                <span><strong>{currentFile.displayName}</strong><small>Works for 10 minutes, and stops early if you remove the tool&apos;s access.</small></span>
                <select value={grantAgentId ?? ""} onChange={(event) => setGrantAgentId(Number(event.target.value) || null)} aria-label="Tool" data-help="Choose which tool may read this file for 10 minutes.">
                  <option value="">Choose a tool</option>
                  {agents.filter((agent) => agent.enabled).map((agent) => <option value={agent.id} key={agent.id}>{agent.name}</option>)}
                </select>
                <button type="button" disabled={busy || grantAgentId === null} onClick={() => grantAgentId !== null && onGrantRead(grantAgentId, currentFile.nodeId)} data-help={grantAgentId === null ? "Choose a tool first." : "Lets the chosen tool read this file's contents for 10 minutes. Private and protected contents stay hidden."}>Allow reading for 10 minutes</button>
              </div>
            ) : <p className="muted">Open a file in Files first, then come back here to share it for 10 minutes.</p>}
          </div>

          <div className="dashboard-card" data-help="What each tool asked for, and whether Code Hangar allowed it. File contents and answers are never stored here.">
            <h3>Requests made by these tools</h3>
            {activity.length === 0 ? <p className="muted">No requests yet.</p> : (
              <div className="automation-activity-list">
                {activity.slice(0, 100).map((entry) => (
                  <div key={entry.id} title={automationActivityTitle(entry)}>
                    <strong>{automationActivityLabel(entry.method)}</strong>
                    <span className={entry.status === "allowed" ? "status-good" : "status-warning"}>{entry.status === "allowed" ? "Allowed" : entry.status === "denied" ? "Refused" : entry.status}</span>
                    <small>{entry.agentName ?? "Unknown program"} · {localTime(entry.createdAt)}</small>
                    {entry.status === "allowed" ? null : <p>{entry.detail}</p>}
                  </div>
                ))}
              </div>
            )}
          </div>
      </>
      {error ? <p ref={actionErrorRef} tabIndex={-1} className="scan-error" role="alert">{error}</p> : null}
    </section>
  );
}

type ApprovedRequestResult = { text: string; recovery: boolean };

/** Where a request points, in words: the checked plan's target when there is one. */
function requestTargetLabel(request: AgentActionRequest): string | null {
  if (request.payloadJson) {
    try {
      const payload = JSON.parse(request.payloadJson) as { plan?: { target?: { displayName?: string; path?: string } } };
      const target = payload.plan?.target;
      if (target?.path) return target.path;
      if (target?.displayName) return target.displayName;
    } catch {
      // A payload that doesn't parse falls back to the request's own label below.
    }
  }
  return request.detail ?? null;
}

/** The result line after an approval, built from what the backend reports it did. */
export function approvedRequestResult(request: Pick<AgentActionRequest, "kind" | "agentName">, resolved: Pick<AgentActionRequest, "resultJson"> | null, inputs: ResolveInputs): ApprovedRequestResult {
  let outcome: { moved?: number } = {};
  try {
    outcome = resolved?.resultJson ? JSON.parse(resolved.resultJson) as { moved?: number } : {};
  } catch {
    outcome = {};
  }
  switch (request.kind) {
    case "read_body":
      return { text: `Approved. ${request.agentName} can read that file for 10 minutes.`, recovery: false };
    case "comment_edit":
      return { text: `Approved. The comment was edited${inputs.backupDir ? `, and its old text was backed up to ${inputs.backupDir}` : ""}.`, recovery: false };
    case "comment_delete":
      return { text: `Approved. The comment was deleted${inputs.backupDir ? ` after a backup to ${inputs.backupDir}` : ""}.`, recovery: false };
    case "backup_protected":
      return { text: "Approved. Backup done: every copy checked. Your originals stay where they are, and the backup includes private files.", recovery: true };
    case "move_to_holding":
      return {
        text: `Approved. Backed up and moved ${typeof outcome.moved === "number" ? `${outcome.moved.toLocaleString()} ${outcome.moved === 1 ? "file" : "files"}` : "the files"} to the recovery folder. Nothing is deleted: you can restore them from Recovery. Anything that couldn't be moved stays in the project.`,
        recovery: true
      };
    case "ai_add_folder":
      return { text: "Approved. The folder was added to your projects and scanned.", recovery: false };
    case "ai_backup":
      return { text: "Approved. Backup done in your backup folder for AI requests. Your originals stay where they are.", recovery: true };
    case "ai_move":
      return { text: "Approved. Backed up and moved to your recovery folder for AI requests. Nothing is deleted: you can restore them from Recovery.", recovery: true };
    case "ai_delete":
      return { text: "Approved. Code Hangar deleted the files you saw in the Windows question. Anything it couldn't delete stays.", recovery: false };
    case "ai_setting":
      return { text: "Approved. The folder for AI requests was changed.", recovery: false };
    default:
      return { text: "Approved.", recovery: false };
  }
}

/** AI total control v2 kinds: the destination comes from Settings, and Windows asks once more. */
export function isAiRequestKind(kind: string): boolean {
  return kind === "ai_add_folder" || kind === "ai_backup" || kind === "ai_move" || kind === "ai_delete" || kind === "ai_setting";
}

/**
 * Why a comment request can't be approved yet, or null. Editing a comment always needs a
 * backup (the backend refuses an edit without one, so the old text stays restorable);
 * deleting keeps the backup optional.
 */
export function commentApprovalBlockedReason(kind: string, backupChecked: boolean, backupDir: string | null): string | null {
  if (kind !== "comment_edit" && kind !== "comment_delete") return null;
  const backupRequired = kind === "comment_edit";
  if ((backupChecked || backupRequired) && !backupDir) {
    return backupRequired
      ? "Choose a folder for the comment backup first. Editing needs a backup so the old text can be restored."
      : "Choose a folder for the backup, or untick Back up the comment first.";
  }
  return null;
}

// Connected AI apps: connect Code Hangar to the AI apps it catalogs (Claude, Cursor,
// ChatGPT) over the Model Context Protocol so they can read — and, only if the user opts
// in, annotate — the curated comment/context knowledge. Self-contained: it loads
// its own status and toggles and only needs a confirmation callback for the
// strongly-signposted, accountable switches and the per-app config writes.
export function SettingsConnectedAppsView({
  confirm,
  projects,
  onRecovery,
  handledFinalRemoveEntryIds = [],
  onConnected,
  onFullControlChange,
  onPendingRequestsChange,
  onReviewAiPurge
}: {
  confirm: (message: string) => Promise<boolean>;
  projects: ProjectSummary[];
  /** Opens Recovery; a permanent-delete request passes its file so Recovery can highlight it. */
  onRecovery: (focusPath?: string) => void;
  /** Files Code Hangar has seen deleted permanently, so their requests can be marked handled. */
  handledFinalRemoveEntryIds?: readonly number[];
  /** Called after an app was connected, with its name, so the shell can say what comes next. */
  onConnected?: (appLabel: string) => void;
  /** Tells the shell whether "Let AI apps make changes" is on, so it only looks for requests then. */
  onFullControlChange?: (enabled: boolean) => void;
  /** Tells the shell how many requests wait here, so the count on Settings updates right after an approval or rejection. */
  onPendingRequestsChange?: (count: number) => void;
  /** Opens Recovery's permanent-delete review with only the items AI apps asked to delete. */
  onReviewAiPurge?: (entryIds: number[]) => void;
}) {
  const [hosts, setHosts] = useState<ConnectedAppStatus[]>([]);
  const [projectIds, setProjectIds] = useState<number[]>([]);
  const [projectQuery, setProjectQuery] = useState("");
  const [hostError, setHostError] = useState<{ host: string; message: string } | null>(null);
  const [writeEnabled, setWriteEnabled] = useState(false);
  const [fullControl, setFullControl] = useState(false);
  const [readOnly, setReadOnly] = useState(false);
  const [aiSettings, setAiSettings] = useState<AiRequestSettings | null>(null);
  const [requests, setRequests] = useState<AgentActionRequest[]>([]);
  const [approvingId, setApprovingId] = useState<number | null>(null);
  const [backupChecked, setBackupChecked] = useState(true);
  const [backupDir, setBackupDir] = useState<string | null>(null);
  // Extra strengthened-gate state for the mutation request kinds.
  const [holdingDir, setHoldingDir] = useState<string | null>(null);
  const [includeProtected, setIncludeProtected] = useState(false);
  const [liabilityAck, setLiabilityAck] = useState(false);
  const [recommendAck, setRecommendAck] = useState(false);
  const [crossScopeAck, setCrossScopeAck] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [requestResult, setRequestResult] = useState<ApprovedRequestResult | null>(null);
  // Each connected app's access (by its name), so its card can show its History.
  const [appAgents, setAppAgents] = useState<AutomationAgentSummary[]>([]);
  const [historyHost, setHistoryHost] = useState<string | null>(null);
  const sectionRef = useRef<HTMLElement>(null);
  // Keyboard focus (UI-7): the approve form opens on its Cancel, never on an
  // option or consent checkbox (a stray Space must not tick one). Cancel or Escape
  // goes back to that request's Approve…; once answered, the next request's
  // Approve…, then the previous one's, then the result, then the list heading.
  const requestResultRef = useRef<HTMLDivElement>(null);
  const requestsHeadingRef = useRef<HTMLHeadingElement>(null);
  const approveConfirm = useInlineConfirmFocus(
    approvingId === null ? null : `req-${approvingId}`,
    () => [requestResultRef.current, requestsHeadingRef.current]
  );
  const visibleProjects = useMemo(() => {
    const query = projectQuery.trim().toLowerCase();
    return projects.filter((project) => !query || `${project.name} ${project.path}`.toLowerCase().includes(query));
  }, [projectQuery, projects]);
  const selectedProjects = useMemo(
    () => projects.filter((project) => projectIds.includes(project.id)),
    [projectIds, projects]
  );
  const projectName = useCallback(
    (projectId: number | null | undefined) => projectId == null ? null : projects.find((project) => project.id === projectId)?.name ?? null,
    [projects]
  );

  useEffect(() => {
    const knownIds = new Set(projects.map((project) => project.id));
    setProjectIds((current) => current.filter((projectId) => knownIds.has(projectId)));
  }, [projects]);

  // A waiting request is the first thing to see: open the section that holds this panel.
  useEffect(() => {
    if (requests.length === 0) return;
    const section = sectionRef.current?.closest("details");
    if (section && !section.open) section.open = true;
  }, [requests.length]);

  // Keep the count on Settings in the navigation in step with this list once it has loaded.
  useEffect(() => {
    if (loaded && !loadError) onPendingRequestsChange?.(requests.length);
  }, [loadError, loaded, onPendingRequestsChange, requests.length]);

  const toggleProject = (projectId: number) => {
    setProjectIds((current) => current.includes(projectId)
      ? current.filter((item) => item !== projectId)
      : [...current, projectId]);
  };

  const reloadRequests = useCallback(async () => {
    const connectorApi = await requireConnectorApi();
    setRequests((await connectorApi.agentRequestsPending()).filter((request) => !isAiPurgeRequest(request)));
  }, []);

  // A request that arrives while this page is open shows up without leaving it.
  useEffect(() => {
    const again = () => void reloadRequests().catch(() => undefined);
    window.addEventListener(AI_REQUESTS_CHANGED_EVENT, again);
    return () => window.removeEventListener(AI_REQUESTS_CHANGED_EVENT, again);
  }, [reloadRequests]);

  const reload = useCallback(async () => {
    setLoaded(false);
    setLoadError(null);
    try {
      const connectorApi = await requireConnectorApi();
      const [hostList, write, full, frozen, pending, aiRequestSettings] = await Promise.all([
        connectorApi.connectedAppStatus(),
        connectorApi.commentWriteEnabled(),
        connectorApi.mcpFullControlEnabled(),
        connectorApi.mcpReadOnlyMode(),
        connectorApi.agentRequestsPending(),
        connectorApi.aiRequestSettings()
      ]);
      setHosts(hostList);
      setAppAgents(await connectorApi.automationAgents().catch(() => []));
      setAiSettings(aiRequestSettings);
      setWriteEnabled(write);
      setFullControl(full);
      onFullControlChange?.(full);
      setReadOnly(frozen);
      setRequests(pending.filter((request) => !isAiPurgeRequest(request)));
      setLoadError(null);
      setError(null);
    } catch (err) {
      setLoadError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoaded(true);
    }
  }, [onFullControlChange]);

  useEffect(() => {
    void reload();
  }, [reload]);

  // A request appears out-of-band: a connected app files it while this panel is
  // already open. Total control is the only tier that can queue one, so while it is
  // on, poll for pending requests and also refresh the moment the window regains
  // focus (e.g. right after switching back from the AI app that just asked). Without
  // this, a queued request stayed invisible until the panel was remounted.
  useEffect(() => {
    if (!fullControl) return;
    let cancelled = false;
    let refreshing = false;
    let timer: number | null = null;
    const schedule = (delay: number) => {
      if (cancelled) return;
      if (timer !== null) window.clearTimeout(timer);
      timer = window.setTimeout(refresh, delay);
    };
    const refresh = () => {
      if (cancelled || refreshing) return;
      if (document.hidden) {
        schedule(30_000);
        return;
      }
      refreshing = true;
      void reloadRequests().catch(() => {}).finally(() => {
        refreshing = false;
        schedule(4_000);
      });
    };
    const onVisibilityChange = () => {
      if (!document.hidden) {
        if (timer !== null) window.clearTimeout(timer);
        schedule(100);
      }
    };
    schedule(4_000);
    window.addEventListener("focus", refresh);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      cancelled = true;
      if (timer !== null) window.clearTimeout(timer);
      window.removeEventListener("focus", refresh);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [fullControl, reloadRequests]);

  const isMutationKind = (kind: string) =>
    kind === "backup_protected" || kind === "move_to_holding" || kind === "final_remove";
  const describeRequest = (request: AgentActionRequest) => {
    const who = request.agentName;
    const target = requestTargetLabel(request);
    switch (request.kind) {
      case "comment_edit":
        return `${who} wants to edit a comment`;
      case "comment_delete":
        return `${who} wants to delete a comment`;
      case "read_body":
        return `${who} wants to read one file's contents for 10 minutes`;
      case "backup_protected":
        return `${who} wants to back up ${target ?? "a folder"}, including private files such as .env or keys`;
      case "move_to_holding":
        return `${who} wants to move ${target ?? "files"} to a recovery folder`;
      case "final_remove":
        return `${who} wants you to delete ${target ?? "files"} from a recovery folder for good`;
      case "ai_add_folder":
      case "ai_backup":
      case "ai_move":
      case "ai_delete":
      case "ai_setting":
        return request.detail ? `${who} asks: ${request.detail}` : `${who} sent a request`;
      default:
        return `${who} sent a request`;
    }
  };
  const requestContext = (request: AgentActionRequest) => {
    const project = projectName(request.projectId);
    // A queued cleanup request is kept for 30 minutes (hangar-api, cleanup request-review);
    // after that it leaves this list by itself, so the row says until when it waits.
    const createdMs = Date.parse(request.createdAt);
    const waitsUntil = (request.kind === "backup_protected" || request.kind === "move_to_holding") && Number.isFinite(createdMs)
      ? `waits until ${localTime(new Date(createdMs + 30 * 60 * 1000).toISOString())}`
      : null;
    return [
      project ? `Project: ${project}` : "No project",
      request.crossScope ? "outside the projects you gave it" : null,
      `asked ${localTime(request.createdAt)}`,
      waitsUntil
    ].filter(Boolean).join(" · ");
  };

  const approveRequestHelp = (request: AgentActionRequest) => {
    if (isAiRequestKind(request.kind)) {
      return "Opens this request. Code Hangar checks everything again and asks you once more in Windows before doing anything.";
    }
    if (request.kind === "read_body") {
      return "Opens the approval form. The app gets nothing from the file unless you approve.";
    }
    if (isMutationKind(request.kind)) {
      return "Opens this request so you can see what it would change. Code Hangar checks everything again before doing anything.";
    }
    return "Opens this comment change. You can back up the comment first.";
  };

  // Opening the approve panel is the first deliberate step; clicking "Approve" raises
  // the second confirmation. For mutation kinds the strengthened gate adds the
  // liability acknowledgement, recommendation and folder pickers; cross-scope
  // requests add authorization. Final removal uses the separate Recovery review.
  const openApprove = (request: AgentActionRequest) => {
    setApprovingId(request.id);
    setBackupChecked(true);
    setBackupDir(null);
    setHoldingDir(null);
    setIncludeProtected(false);
    setLiabilityAck(false);
    setRecommendAck(false);
    setCrossScopeAck(false);
    setError(null);
    setRequestResult(null);
  };

  const cancelApprove = () => {
    setApprovingId(null);
    setBackupDir(null);
    setHoldingDir(null);
    setError(null);
  };
  /** Cancel and Escape: the same cancel, with focus going back to Approve…. */
  const cancelApproveForm = () => {
    approveConfirm.markCancelled();
    cancelApprove();
  };

  const chooseHoldingFolder = async () => {
    const dir = await api.pickFolder("Choose the recovery folder to move the files into");
    if (dir) {
      setHoldingDir(dir);
    }
  };

  const chooseBackupFolder = async () => {
    const dir = await api.pickFolder("Choose a folder for the backup");
    if (dir) {
      setBackupDir(dir);
    }
  };

  // A refused approval or rejection can also close the request (for example, the app lost its
  // access since it asked, or the request was already answered). Its form disappears with it,
  // so keep the reason on screen as the result instead of an error nobody can see.
  const closeIfNoLongerWaiting = async (request: AgentActionRequest, message: string) => {
    try {
      const connectorApi = await requireConnectorApi();
      const pending = (await connectorApi.agentRequestsPending()).filter((item) => !isAiPurgeRequest(item));
      setRequests(pending);
      if (pending.some((item) => item.id === request.id)) return;
      setApprovingId((current) => current === request.id ? null : current);
      setBackupDir(null);
      setHoldingDir(null);
      setError(null);
      setRequestResult({ text: `${request.agentName}'s request is no longer waiting. ${message}`, recovery: false });
    } catch {
      // Couldn't check the list: the error stays where it is.
    }
  };

  const finishApprove = async (request: AgentActionRequest, inputs: ResolveInputs) => {
    setBusy(true);
    try {
      const connectorApi = await requireConnectorApi();
      const resolved = await connectorApi.agentRequestResolve(request.id, true, inputs);
      setApprovingId(null);
      setBackupDir(null);
      setHoldingDir(null);
      setRequestResult(approvedRequestResult(request, resolved ?? null, inputs));
      await reloadRequests();
      setError(null);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      setError(message);
      await closeIfNoLongerWaiting(request, message);
    } finally {
      setBusy(false);
    }
  };

  const confirmApprove = async (request: AgentActionRequest) => {
    if (request.kind === "final_remove") {
      onRecovery();
      return;
    }
    // AI total control v2: the folders come from Settings, and the backend asks the
    // Windows question with the exact facts before it does anything.
    if (isAiRequestKind(request.kind)) {
      if (!(await confirm(`${request.agentName} asked for this, not you. Go ahead? Windows asks you once more and shows exactly what happens.`))) return;
      await finishApprove(request, {});
      return;
    }
    // Comment + read-body kinds keep the light gate (optional easy backup).
    if (!isMutationKind(request.kind)) {
      // Editing a comment always needs a backup (the backend refuses without one, so the
      // old text stays recoverable). Only deleting keeps the backup optional.
      const backupRequired = request.kind === "comment_edit";
      const blockedReason = commentApprovalBlockedReason(request.kind, backupChecked, backupDir);
      if (blockedReason) {
        setError(blockedReason);
        return;
      }
      const willBackUp = (backupChecked || backupRequired) && backupDir != null;
      if (request.kind === "read_body") {
        if (!(await confirm(`Let ${request.agentName} read this file's contents for 10 minutes?`))) return;
        await finishApprove(request, {});
        return;
      }
      if (
        !(await confirm(
          `Change this comment in your name? Code Hangar will ${request.kind === "comment_delete" ? "delete" : "edit"} it for ${request.agentName}${willBackUp ? ", after backing it up" : ", without a backup"}. This can't be undone in Code Hangar.`
        ))
      ) {
        return;
      }
      await finishApprove(request, { backupDir: willBackUp ? backupDir : null });
      return;
    }

    // Mutation kinds: the strengthened gate.
    const needsBackupFolder = request.kind === "backup_protected" || request.kind === "move_to_holding";
    if (needsBackupFolder && !backupDir) {
      setError("Choose a backup folder first.");
      return;
    }
    if (request.kind === "move_to_holding" && !holdingDir) {
      setError("Choose a recovery folder first.");
      return;
    }
    if (request.kind === "backup_protected" && !includeProtected) {
      setError("Tick Also back up private files to go ahead: this request is for private files.");
      return;
    }
    if (!liabilityAck || !recommendAck) {
      setError("Tick both checkboxes to go ahead.");
      return;
    }
    if (request.crossScope && !crossScopeAck) {
      setError("Tick Allow this app outside its projects to go ahead.");
      return;
    }
    if (
      !(await confirm(
        `${request.agentName} asked for this, not you. Code Hangar checked the files; the decision is yours. Go ahead with this ${request.kind === "move_to_holding" ? "backup and move" : "backup of private files"} in your name?`
      ))
    ) {
      return;
    }
    await finishApprove(request, {
      backupDir: needsBackupFolder ? backupDir : null,
      holdingRoot: request.kind === "move_to_holding" ? holdingDir : null,
      includeProtectedOptIn: includeProtected,
      crossScopeAuthorized: crossScopeAck
    });
  };

  // `handled`: the file this permanent-delete request names is already deleted,
  // and the person closes the request with Mark as handled. Same call as Reject.
  const rejectRequest = async (request: AgentActionRequest, { handled = false }: { handled?: boolean } = {}) => {
    const question = handled
      ? `Mark ${request.agentName}'s request as handled? This closes it the same way Reject does, so ${request.agentName} sees it as rejected. Nothing else changes.`
      : `Reject this request from ${request.agentName}? Nothing changes.`;
    if (!(await confirm(question))) {
      return;
    }
    setBusy(true);
    try {
      const connectorApi = await requireConnectorApi();
      await connectorApi.agentRequestResolve(request.id, false, {});
      setRequestResult({
        text: handled
          ? `Marked as handled. ${request.agentName}'s request is closed.`
          : `Rejected. Nothing changed. ${request.agentName}'s request is closed.`,
        recovery: false
      });
      await reloadRequests();
      setError(null);
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      setError(message);
      await closeIfNoLongerWaiting(request, message);
    } finally {
      setBusy(false);
    }
  };

  // The file this permanent-delete request names is already deleted permanently.
  const finalRemoveHandled = (request: AgentActionRequest) =>
    request.targetId != null && handledFinalRemoveEntryIds.includes(request.targetId);

  const toggleWrite = async () => {
    const next = !writeEnabled;
    if (
      next &&
      !(await confirm(
        "Let connected AI apps write comments?\n\nThey can add comments and edit only the ones they wrote, never yours. A weaker AI may leave unhelpful comments that you'll need to tidy up. Turn it on?"
      ))
    ) {
      return;
    }
    setBusy(true);
    try {
      const connectorApi = await requireConnectorApi();
      await connectorApi.setCommentWriteEnabled(next);
      setWriteEnabled(next);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const toggleFullControl = async () => {
    const next = !fullControl;
    if (next) {
      if (
        !(await confirm(
          "Let AI apps make changes?\n\nA connected AI app could then do in Code Hangar what you can do, in the projects you gave it: add and scan folders, back up files, edit files (the old text is kept), put files back from a recovery folder and change settings other than its own permissions. Moving or deleting files, deleting Code Hangar's own data and reading private files still wait for your yes. Pause all AI changes stops all of it at once. Continue?"
        ))
      ) {
        return;
      }
      if (
        !(await confirm(
          "One more check.\n\nWith this on, connected apps make these changes without asking you each time, as if you had clicked them yourself. Code Hangar checks project permissions, protected files, files in use and backups every time. You choose below how moves and deletes are confirmed. Turn it on?"
        ))
      ) {
        return;
      }
    }
    setBusy(true);
    try {
      const connectorApi = await requireConnectorApi();
      await connectorApi.setMcpFullControlEnabled(next);
      setFullControl(next);
      onFullControlChange?.(next);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const toggleReadOnly = async () => {
    const next = !readOnly;
    setBusy(true);
    try {
      const connectorApi = await requireConnectorApi();
      await connectorApi.setMcpReadOnlyMode(next);
      setReadOnly(next);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const register = async (host: ConnectedAppStatus) => {
    if (projectIds.length === 0) {
      setHostError({ host: host.host, message: "Choose at least one project in Step 1 first." });
      return;
    }
    const projectSummary = selectedProjects.length <= 3
      ? selectedProjects.map((project) => project.name).join(", ")
      : `${selectedProjects.slice(0, 3).map((project) => project.name).join(", ")} and ${selectedProjects.length - 3} more`;
    if (
      !(await confirm(
        `Connect ${host.label} to Code Hangar for ${projectIds.length} project${projectIds.length === 1 ? "" : "s"}?\n\nProjects: ${projectSummary}.\n\nCode Hangar backs up ${host.label}'s settings file first, then adds only its own entry. Nothing else in the file changes. ${host.label} will read only these projects, file contents included, and can change something only if "Let AI apps make changes" is on.`
      ))
    ) {
      return;
    }
    setBusy(true);
    setHostError(null);
    try {
      const connectorApi = await requireConnectorApi();
      const updated = await connectorApi.connectedAppRegister(host.host, projectIds);
      // The backend returns only after it has re-read and verified the entry. Reflect that
      // postcondition immediately instead of leaving a stale "Not connected" card until remount.
      setHosts((current) => current.map((item) => (item.host === updated.host ? updated : item)));
      setProjectIds([]);
      setProjectQuery("");
      setError(null);
      onConnected?.(host.label);
    } catch (err) {
      setHostError({ host: host.host, message: err instanceof Error ? err.message : String(err) });
    } finally {
      setBusy(false);
    }
  };

  const remove = async (host: ConnectedAppStatus) => {
    if (
      !(await confirm(
        `Disconnect ${host.label}? Code Hangar removes its own entry from ${host.label}'s settings file and stops the app's access key. Everything else in that file stays as it is.`
      ))
    ) {
      return;
    }
    setBusy(true);
    setHostError(null);
    try {
      const connectorApi = await requireConnectorApi();
      const updated = await connectorApi.connectedAppRemove(host.host);
      setHosts((current) => current.map((item) => (item.host === updated.host ? updated : item)));
      setError(null);
    } catch (err) {
      setHostError({ host: host.host, message: err instanceof Error ? err.message : String(err) });
    } finally {
      setBusy(false);
    }
  };

  const availability = connectedAppsIntegrationAvailabilityState(loaded, loadError, hosts.length);
  if (availability !== "ready") {
    return (
      <IntegrationAvailabilityPanel
        title="Connected AI apps"
        icon={<Plug size={15} />}
        state={availability}
        error={loadError}
        loadingMessage="Checking which AI apps this version of Code Hangar can connect…"
        notCompiledMessage="This version of Code Hangar doesn't include connected AI apps. Everything else works as usual."
        onRetry={() => void reload()}
      />
    );
  }

  return (
    <section ref={sectionRef} className="pane-section compact">
      <SectionTitle icon={<Plug size={15} />} label="Connect a supported AI app" trailing={<ConceptHelp concept="connectApp" />} />
      <ConnectorRehearsalNotice />
      <p className="help-copy">Let apps such as Claude, Cursor or ChatGPT ask Code Hangar about projects you choose.</p>
      <p className="muted help-copy">
        The app can read the projects you choose as Code Hangar shows them, file contents included. Private files such as .env or keys stay hidden unless you say yes.
        It can&apos;t change anything unless you allow it below. The link between the AI app and Code Hangar stays on this PC. What the app does with what it learns depends on the app and the AI model it uses.
      </p>

      {requests.length > 0 ? (
        <div className="dashboard-card warning-card" data-help="A connected app is asking for something it can't do by itself. Nothing happens until you approve, and Code Hangar checks everything again first.">
          <h3 ref={requestsHeadingRef} tabIndex={-1}>Requests waiting for your approval ({requests.length})</h3>
          {requests.map((request) => (
            <div className="automation-agent-row" key={request.id}>
              <div>
                <strong>{describeRequest(request)}</strong>
                <small>{requestContext(request)}</small>
                {request.currentBody != null ? <small>Now: “{request.currentBody}”</small> : null}
                {request.kind !== "comment_delete" && request.proposedBody ? (
                  <small>Proposed: “{request.proposedBody}”</small>
                ) : null}
              </div>
              {request.kind === "final_remove" ? (
                <FinalRemovalRequestNotice busy={busy} targetPath={request.detail} handled={finalRemoveHandled(request)} onRecovery={onRecovery} onReject={() => void rejectRequest(request, { handled: finalRemoveHandled(request) })} />
              ) : approvingId === request.id ? (
                <div className="request-approve" role="group" aria-label={`Approve: ${describeRequest(request)}`} onKeyDown={approveConfirm.onConfirmKeyDown(cancelApproveForm, busy)}>
                  {isAiRequestKind(request.kind) ? (
                    <p className="muted help-copy">
                      {request.kind === "ai_delete"
                        ? "A connected app asked for this, not you. Windows shows you the exact list before anything is deleted. Files with secrets, files other projects use and open files always stay."
                        : request.kind === "ai_setting"
                          ? "A connected app proposes this folder. Windows shows you the current and the new folder; nothing changes unless you say yes."
                          : "A connected app asked for this, not you. Code Hangar uses the folders you set under Where AI requests go, and Windows asks you once more."}
                    </p>
                  ) : isMutationKind(request.kind) ? (
                    <>
                      <p className="comment-error"><AlertTriangle size={13} /> A connected tool asked for this, not you. Code Hangar checked the files; you decide. Approve only if you want these files backed up or moved.</p>
                      {request.kind === "backup_protected" || request.kind === "move_to_holding" ? (
                        <button type="button" className="secondary-button slim" disabled={busy} onClick={() => void chooseBackupFolder()} data-help="Choose the folder the backup goes into. Every copy is checked before anything else happens.">
                          {backupDir ? `Backup folder: ${backupDir}` : "Choose backup folder…"}
                        </button>
                      ) : null}
                      {request.kind === "move_to_holding" ? (
                        <button type="button" className="secondary-button slim" disabled={busy} onClick={() => void chooseHoldingFolder()} data-help="Choose the recovery folder the files move into. Nothing is deleted, and you can restore them from Recovery.">
                          {holdingDir ? `Recovery folder: ${holdingDir}` : "Choose recovery folder…"}
                        </button>
                      ) : null}
                      {request.kind === "backup_protected" || request.kind === "move_to_holding" ? (
                        <label className="toggle-row" data-help="Private files (like .env or keys) are copied into the backup, secrets included. Anyone who can open that folder can read them.">
                          <input type="checkbox" checked={includeProtected} disabled={busy} onChange={(event) => setIncludeProtected(event.target.checked)} />
                          <span><strong>Also back up private files</strong><small>Their contents, including any passwords or keys, are copied into the backup. A request to back up private files needs this.</small></span>
                        </label>
                      ) : null}
                      {request.crossScope ? (
                        <label className="toggle-row" data-help="This request touches a project you didn't give this app. Tick only if you want to allow it this once.">
                          <input type="checkbox" checked={crossScopeAck} disabled={busy} onChange={(event) => setCrossScopeAck(event.target.checked)} />
                          <span><strong>Allow this app outside its projects</strong><small>You didn&apos;t give this app access to the project this request touches.</small></span>
                        </label>
                      ) : null}
                      <label className="toggle-row" data-help="Confirms you understand this can lose data and you choose to go ahead yourself.">
                        <input type="checkbox" checked={liabilityAck} disabled={busy} onChange={(event) => setLiabilityAck(event.target.checked)} />
                        <span><strong>I take responsibility for this</strong><small>I know this could lose data, and I want to go ahead.</small></span>
                      </label>
                      <label className="toggle-row" data-help="Confirms you read Code Hangar's advice against this request and still want to go ahead.">
                        <input type="checkbox" checked={recommendAck} disabled={busy} onChange={(event) => setRecommendAck(event.target.checked)} />
                        <span><strong>Go ahead against the advice</strong><small>I understand Code Hangar advises against this, and I choose to continue.</small></span>
                      </label>
                    </>
                  ) : request.kind === "read_body" ? (
                    <p className="muted help-copy">{request.agentName} can read this file for 10 minutes. No file changes.</p>
                  ) : (
                    <>
                      {request.kind === "comment_edit" ? (
                        <p className="muted help-copy">Editing a comment needs a backup first, so its old text can be restored.</p>
                      ) : (
                        <label className="toggle-row" data-help="Recommended, but optional. When ticked, the comment is copied to a folder you choose and checked before it's deleted.">
                          <input type="checkbox" checked={backupChecked} disabled={busy} onChange={(event) => setBackupChecked(event.target.checked)} />
                          <span><strong>Back up the comment first</strong><small>Recommended. Untick to go ahead without a backup.</small></span>
                        </label>
                      )}
                      {backupChecked || request.kind === "comment_edit" ? (
                        <button type="button" className="secondary-button slim" disabled={busy} onClick={() => void chooseBackupFolder()} data-help="Choose the folder the comment backup goes into.">
                          {backupDir ? `Backup folder: ${backupDir}` : "Choose backup folder…"}
                        </button>
                      ) : null}
                    </>
                  )}
                  {error ? <p className="scan-error" role="alert">{error}</p> : null}
                  <div className="inline-actions">
                    <button type="button" className={isMutationKind(request.kind) || request.kind === "ai_delete" || request.kind === "ai_move" ? "danger-button slim" : "primary-button slim"} disabled={busy} onClick={() => { approveConfirm.rememberNeighbours(requests.map((item) => `req-${item.id}`), `req-${request.id}`); void confirmApprove(request); }} data-help="Does this in your name. You'll be asked to confirm once more.">
                      {isMutationKind(request.kind) || isAiRequestKind(request.kind) ? "Approve action" : request.kind === "read_body" ? "Grant access" : "Approve change"}
                    </button>
                    <button type="button" className="secondary-button slim" autoFocus disabled={busy} onClick={cancelApproveForm} data-help="Closes this form without approving or rejecting. The request keeps waiting.">
                      Cancel
                    </button>
                  </div>
                </div>
              ) : (
                <div className="inline-actions">
                  <button type="button" ref={approveConfirm.triggerRef(`req-${request.id}`)} className="primary-button slim" disabled={busy} onClick={() => openApprove(request)} data-help={approveRequestHelp(request)}>
                    Approve…
                  </button>
                  <button type="button" className="secondary-button slim" disabled={busy} onClick={() => void rejectRequest(request)} data-help="Refuses this request. Nothing changes.">
                    Reject
                  </button>
                </div>
              )}
            </div>
          ))}
        </div>
      ) : null}

      {requestResult ? (
        <div ref={requestResultRef} className="dashboard-card connected-app-request-result" role="status" tabIndex={-1}>
          <p>{requestResult.text}</p>
          {requestResult.recovery ? (
            <button type="button" className="secondary-button slim" onClick={() => onRecovery()} data-help="Opens Recovery, where backups and moved files are listed. Nothing changes.">Open Recovery</button>
          ) : null}
        </div>
      ) : null}

      <div className="dashboard-card connected-app-project-scope" data-help="Every new connection sees only the projects you tick here. No projects ticked never means all projects.">
        <div className="card-title-row">
          <h3>Step 1: Choose which projects the app may see</h3>
          <span className={projectIds.length > 0 ? "status-good" : "status-warning"}>{projectIds.length} selected</span>
        </div>
        <p className="muted help-copy">Pick only what the app needs. This applies to the next app you connect. To change an app that&apos;s already connected, disconnect it and connect it again.</p>
        <label className="field-label" data-help="Filters the list below by project name or folder. It doesn't change what's ticked.">
          Find project
          <input value={projectQuery} onChange={(event) => setProjectQuery(event.target.value)} placeholder="Project name or folder" />
        </label>
        <div className="automation-choice-list project-scope-list" role="group" aria-label="Projects the next AI app may see">
          {visibleProjects.map((project) => (
            <label className="toggle-row" key={project.id} data-help={`Let the next app you connect see ${project.name}.`}>
              <input type="checkbox" checked={projectIds.includes(project.id)} onChange={() => toggleProject(project.id)} />
              <span><strong>{project.name}</strong><small>{displayLocalPath(project.path)}</small></span>
            </label>
          ))}
          {visibleProjects.length === 0 ? <p className="muted">No projects match this search.</p> : null}
        </div>
        {projectIds.length === 0 ? <p className="warning-inline">Choose at least one project. Connect stays off until you do.</p> : null}
      </div>

      <h3 className="connected-app-step">Step 2: Connect an app</h3>
      {hosts.map((host) => (
        <div className="dashboard-card" key={host.host} data-help={`Code Hangar adds its own entry to ${host.label}'s settings file. It backs the file up first and changes nothing else.`}>
          <div className="card-title-row">
            <h3>{host.label}</h3>
            <span className={host.registered ? "status-good" : host.readable ? "status-muted" : "status-warning"}>
              {host.registered ? "Connected" : !host.readable ? "Cannot read app settings" : host.configExists ? "Not connected" : "App settings not created yet"}
            </span>
          </div>
          <small className="muted">Settings file: <code className="path-code">{host.configPath}</code></small>
          {host.registered ? (
            <p className="muted help-copy">Restart {host.label} if you just connected it, then look for Code Hangar in its tools. To change which projects it can see, disconnect it and connect it again.</p>
          ) : host.readable && !host.configExists ? (
            <p className="muted help-copy">Code Hangar creates this settings file when you connect. If {host.label} isn&apos;t installed yet, install it first.</p>
          ) : null}
          <div className="inline-actions">
            {host.registered ? (
              <>
                {connectedAgentFor(appAgents, host.label) ? (
                  <button type="button" className="secondary-button" aria-expanded={historyHost === host.host} onClick={() => setHistoryHost((current) => current === host.host ? null : host.host)} data-help={`What ${host.label} asked for or had Code Hangar do, newest first, and whether it was done. Never file contents or keys.`}>
                    History
                  </button>
                ) : null}
                <button type="button" className="secondary-button" disabled={busy} onClick={() => void remove(host)} data-help={`Removes Code Hangar from ${host.label} and stops its access key.`}>
                  Disconnect
                </button>
              </>
            ) : (
              <button type="button" className="primary-button" disabled={busy || !host.readable || projectIds.length === 0} onClick={() => void register(host)} data-help={!host.readable ? "Code Hangar can't read this app's settings file, so it won't change it." : projectIds.length === 0 ? "Choose at least one project in Step 1 first." : `Adds Code Hangar to ${host.label} with its own access key, limited to the ${projectIds.length} project${projectIds.length === 1 ? "" : "s"} you chose.`}>
                <Plug size={14} /> Connect
              </button>
            )}
          </div>
          {!host.readable ? (
            <p className="comment-error">Code Hangar can&apos;t read this app&apos;s settings file (it may be damaged or in a format Code Hangar doesn&apos;t know), so it won&apos;t touch it. Fix the file in {host.label}, then open this page again.</p>
          ) : null}
          {hostError?.host === host.host ? <p className="scan-error" role="alert">{hostError.message}</p> : null}
          {host.registered && historyHost === host.host && connectedAgentFor(appAgents, host.label) ? (
            <AiAppHistory agentId={connectedAgentFor(appAgents, host.label)!.id} appName={host.label} labelFor={automationActivityLabel} pendingRequests={requests} />
          ) : null}
        </div>
      ))}

      <div className={`dashboard-card ${readOnly ? "warning-card" : ""}`} data-help="Stops every change from connected apps at once. They can still read what you allowed.">
        <label className="toggle-row">
          <input type="checkbox" checked={readOnly} disabled={busy} onChange={() => void toggleReadOnly()} />
          <span>
            <strong>Pause all AI changes</strong>
            <small>
              Off by default. Connected apps can still read what you allowed, but they can&apos;t change anything, and
              waiting requests can&apos;t be approved until you turn this off. This overrides the two switches below.
            </small>
          </span>
        </label>
      </div>
      <AiHiddenNoticesSwitch />

      <h3 className="connected-app-step"><Term help={CONNECTOR_TERM_HELP.extraPermissions}>Extra permissions</Term> (optional)</h3>
      <div className={`dashboard-card ${writeEnabled ? "warning-card" : ""}`} data-help="Off by default. Connected apps can add comments and edit only their own; they can never change a comment you wrote.">
        <label className="toggle-row">
          <input type="checkbox" checked={writeEnabled} disabled={busy} onChange={() => void toggleWrite()} />
          <span>
            <strong>Let AI apps write comments</strong>
            <small>
              Off by default. When on, connected apps can add comments and edit the ones they wrote. They can never
              change yours. A weaker AI may leave unhelpful comments that you&apos;ll need to tidy up.
            </small>
          </span>
        </label>
      </div>

      <div className={`dashboard-card ${fullControl ? "danger-card" : ""}`} data-help="Off by default. Lets a connected AI app make the changes you can make in Code Hangar, in its projects. Moves and deletes still wait for you.">
        <label className="toggle-row">
          <input type="checkbox" checked={fullControl} disabled={busy} onChange={() => void toggleFullControl()} />
          <span>
            <strong><AlertTriangle size={13} /> Let AI apps make changes</strong>
            <small>
              Off by default. Connected apps and paired <Term help={CONNECTOR_TERM_HELP.cliProfile}>CLI profiles</Term> can then do what you can
              do in Code Hangar, only in the projects you gave them: add and scan folders, back up files, edit files
              (the old text is kept), put files back and change settings other than their own permissions. Moving or
              deleting files, deleting Code Hangar's own data and reading private files still wait for your yes, and
              Code Hangar checks every protection again first.
              Files with secrets, files other projects use and open files are never deleted.
              An AI app can never change its own permissions or these switches.
              An app can also ask you to type an AI key: Windows' own key window opens, and the app never sees the key.
            </small>
          </span>
        </label>
      </div>

      {fullControl ? (
        <AiRequestSettingsCard settings={aiSettings} busy={busy} onChange={setAiSettings} onError={setError} />
      ) : null}

      {fullControl ? <AiKeyEntryCard /> : null}

      {fullControl ? <AiPurgeCard confirm={confirm} onReviewRecovery={onReviewAiPurge} /> : null}

      {error && (approvingId === null || !requests.some((request) => request.id === approvingId)) ? <p className="scan-error" role="alert">{error}</p> : null}
    </section>
  );
}

/**
 * AI total control v2: the fixed folders AI-requested backups and moves go into, and how
 * the person confirms moves and deletes. The person changes them here; AI apps are told
 * them and may change them too, like other settings that aren't their own permissions.
 */
export function AiRequestSettingsCard({
  settings,
  busy,
  onChange,
  onError
}: {
  settings: AiRequestSettings | null;
  busy: boolean;
  onChange: (settings: AiRequestSettings) => void;
  onError: (message: string | null) => void;
}) {
  const [saving, setSaving] = useState(false);
  const disabled = busy || saving || settings === null;
  const run = async (work: () => Promise<AiRequestSettings>) => {
    setSaving(true);
    try {
      onChange(await work());
      onError(null);
    } catch (err) {
      onError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  };
  const chooseFolder = async (setting: "backup_folder" | "recovery_folder") => {
    const folder = await api.pickFolder(setting === "backup_folder" ? "Choose the backup folder for AI requests" : "Choose the recovery folder for AI requests");
    if (!folder) return;
    await run(async () => (await requireConnectorApi()).setAiRequestFolder(setting, folder));
  };
  const setInList = async (inList: boolean) => {
    if (settings === null || settings.moveDeleteInList === inList) return;
    await run(async () => (await requireConnectorApi()).setAiMoveDeleteInList(inList));
  };
  return (
    <div className="dashboard-card ai-request-settings" data-help="Where backups and moves that AI apps ask for go, and how you confirm moves and deletes. AI apps are told these folders and can only propose a change, which Windows asks you about.">
      <h3>Where AI requests go</h3>
      <div className="automation-agent-row">
        <div>
          <strong>Backup folder for AI requests</strong>
          <small>{settings?.backupFolder ?? "Not set yet. AI apps can't ask for backups or moves until you choose one."}</small>
        </div>
        <button type="button" className="secondary-button slim" disabled={disabled} onClick={() => void chooseFolder("backup_folder")} data-help="Choose the folder. Windows then shows you the current and the new folder before it changes.">
          {settings?.backupFolder ? "Change…" : "Choose…"}
        </button>
      </div>
      <div className="automation-agent-row">
        <div>
          <strong>Recovery folder for AI requests</strong>
          <small>{settings?.recoveryFolder ?? "Not set yet. AI apps can't ask for moves until you choose one."}</small>
        </div>
        <button type="button" className="secondary-button slim" disabled={disabled} onClick={() => void chooseFolder("recovery_folder")} data-help="Choose the folder. Windows then shows you the current and the new folder before it changes.">
          {settings?.recoveryFolder ? "Change…" : "Choose…"}
        </button>
      </div>
      <fieldset className="removed-notes-choice ai-request-confirmation" disabled={disabled}>
        <legend>How you confirm moves and deletes</legend>
        <label className="toggle-row" data-help="Recommended. Windows asks you straight away, naming the folder and how many files. Before a delete it also shows the exact list.">
          <input type="radio" name="ai-move-delete-confirmation" checked={settings !== null && !settings.moveDeleteInList} onChange={() => void setInList(false)} />
          <span><strong>A Windows question (recommended)</strong><small>Windows asks you straight away. Before a delete it also shows the exact list.</small></span>
        </label>
        <label className="toggle-row" data-help="Requests wait in Requests waiting for your approval until you open Code Hangar. Windows still asks once more when you approve.">
          <input type="radio" name="ai-move-delete-confirmation" checked={settings?.moveDeleteInList === true} onChange={() => void setInList(true)} />
          <span><strong>In Code Hangar&apos;s request list</strong><small>Requests wait here until you look. Windows still asks once more when you approve.</small></span>
        </label>
      </fieldset>
      <small className="muted">
        Adding a folder and making a backup need no confirmation: they don&apos;t move or delete anything. Moves and
        deletes always wait for you.
      </small>
      <AiPrivateGrantsList />
    </div>
  );
}

/**
 * Private-file permissions the person gave AI apps (each one after a Windows question):
 * one file for one read, or a project's private files until the window closes. Stop
 * withdraws one at once.
 */
export function AiPrivateGrantsList({ initial = null }: { initial?: AiPrivateGrant[] | null }) {
  const [grants, setGrants] = useState<AiPrivateGrant[] | null>(initial);
  const [error, setError] = useState<string | null>(null);
  const reload = useCallback(async () => {
    try {
      setGrants(await (await requireConnectorApi()).aiPrivateGrants());
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);
  useEffect(() => {
    if (initial === null) void reload();
  }, [initial, reload]);
  const stop = async (grant: AiPrivateGrant) => {
    try {
      await (await requireConnectorApi()).aiPrivateGrantStop(grant.id);
      await reload();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };
  return (
    <div className="ai-private-grants" data-help="Private files you let AI apps read. Each was allowed in a Windows question. Stop takes a permission back at once.">
      <strong>Private files AI apps may read</strong>
      {grants === null ? null : grants.length === 0 ? (
        <small className="muted">None. An AI app that wants to read a private file asks you in Windows first.</small>
      ) : (
        grants.map((grant) => (
          <div className="automation-agent-row" key={`ai-private-grant-${grant.id}`}>
            <div>
              <strong>{grant.app}</strong>
              <small>
                {grant.kind === "project"
                  ? `Every private file in ${grant.path ?? "a project"}, until you close Code Hangar's window`
                  : `${grant.path ?? "One file"}, for one read`}
              </small>
            </div>
            <button type="button" className="secondary-button slim" onClick={() => void stop(grant)} data-help="Takes this permission back now. The app has to ask again.">
              Stop
            </button>
          </div>
        ))
      )}
      {error ? <p className="scan-error" role="alert">{error}</p> : null}
    </div>
  );
}

function fontSizeLabel(value: "compact" | "comfortable" | "large" | "xlarge") {
  if (value === "compact") return "Small";
  if (value === "large") return "Large";
  if (value === "xlarge") return "Extra large";
  return "Normal";
}

function fontSizeHelp(value: "compact" | "comfortable" | "large" | "xlarge") {
  if (value === "compact") return "Smaller text, so more rows fit on the screen.";
  if (value === "large") return "Bigger text, easier to read on large or high-resolution screens.";
  if (value === "xlarge") return "The biggest text, for the easiest reading.";
  return "The standard text size.";
}

function densityLabel(value: "compact" | "comfortable" | "spacious") {
  if (value === "compact") return "Compact";
  if (value === "spacious") return "Spacious";
  return "Normal";
}

function densityHelp(value: "compact" | "comfortable" | "spacious") {
  if (value === "compact") return "Less space between rows, so lists show more at once.";
  if (value === "spacious") return "More space between rows, easier to click and read.";
  return "The standard spacing between rows.";
}
