import type { PerformanceMode } from "../api";
import { BackendMessageDetails } from "../BackendMessageDetails";
import { ConceptHelp } from "../BeginnerHelp";
import { fileChangeCapabilityLabel, type CapabilityCheckState } from "../capabilityPresentation";
import type { SecurityStatus, ShellIntegrationStatus, SystemResourceProfile } from "../types";
import { formatBytes } from "../ui";
import { lazy, Suspense } from "react";
import { CliToolQuestionCard } from "./CliToolQuestionCard";
import { SettingsDiagnosticsExportCard, SettingsGlossaryCard } from "./SettingsView";

// Settings › System. Loaded only when that page opens, so its copy stays out of the first paint.
const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";
// The base edition is just "Code Hangar"; only the AI Connector carries an edition name.
const frontendProductName = connectorFrontendBuild ? "Code Hangar AI Connector" : "Code Hangar";
// Only the AI Connector edition can go online, so only it carries this card.
const InternetUseCard = connectorFrontendBuild ? lazy(() => import("./InternetUseCard")) : null;

export interface SettingsSystemViewProps {
  security: SecurityStatus | null;
  mutationAvailable: boolean;
  mutationCapabilityCheck: CapabilityCheckState;
  advancedMode: boolean;
  shellIntegration: ShellIntegrationStatus | null;
  shellIntegrationBusy: boolean;
  shellIntegrationError: string | null;
  updateShellIntegration: (markdown: boolean, contextMenu: boolean) => Promise<void>;
  updateBackgroundStartup: (enabled: boolean) => Promise<void>;
  openWindowsDefaultApps: () => Promise<void>;
  refreshProjectsInBackground: () => Promise<void>;
  resourceProfile: SystemResourceProfile | null;
  resourceProfileLoading: boolean;
  resourceProfileError: string | null;
  loadSystemResourceProfile: () => Promise<void>;
  performanceMode: PerformanceMode;
  choosePerformanceMode: (mode: PerformanceMode) => void;
}

export function SettingsSystemView({
  security,
  mutationAvailable,
  mutationCapabilityCheck,
  advancedMode,
  shellIntegration,
  shellIntegrationBusy,
  shellIntegrationError,
  updateShellIntegration,
  updateBackgroundStartup,
  openWindowsDefaultApps,
  refreshProjectsInBackground,
  resourceProfile,
  resourceProfileLoading,
  resourceProfileError,
  loadSystemResourceProfile,
  performanceMode,
  choosePerformanceMode
}: SettingsSystemViewProps) {
  return (
    <section className="pane-section tool-content-section settings-system-view">
      <div className="settings-section-lead">
        <strong>This version and Windows</strong>
        <span>What this version of Code Hangar can do, and how it works with Windows. Speed and support options open when you need them.</span>
      </div>
      <div className="dashboard-grid wide settings-system-grid">
        <div className="dashboard-card" data-help="Plain facts about what this version of Code Hangar can and can't do on your PC.">
          <div className="heading-with-help"><h3>This version</h3><ConceptHelp concept="systemVersion" /></div>
          <dl className="inspector-list small">
            <dt>Version</dt>
            <dd>{frontendProductName}</dd>
            <dt>File changes</dt>
            <dd>{fileChangeCapabilityLabel(mutationAvailable, mutationCapabilityCheck)}</dd>
            <dt>Internet</dt>
            <dd>{systemInternetFact(security)}</dd>
            <dt>Other programs</dt>
            <dd>{systemConnectionsFact(security)}</dd>
            <dt>Private files</dt>
            <dd>Contents stay hidden unless you choose to show them. Files in .ssh are never shown.</dd>
          </dl>
          {advancedMode && security ? (
            <details className="settings-technical-details">
              <summary data-help="Shows the exact wording of Code Hangar's own safety report, for support.">Technical details</summary>
              <dl className="inspector-list small">
                <dt>Network</dt>
                <dd>{security.outboundNetwork}</dd>
                <dt>File changes</dt>
                <dd>{security.mutationExecutor}</dd>
                <dt>Local connections</dt>
                <dd>{security.agentIpc}</dd>
                <dt>Features</dt>
                <dd>{security.activeFeatures.join(", ")}</dd>
              </dl>
            </details>
          ) : null}
        </div>
        <div className="dashboard-card" data-help="Optional links between Windows and Code Hangar, for your Windows account only. They don't change your project files or force a default app.">
          <div className="heading-with-help"><h3>Windows and File Explorer</h3><ConceptHelp concept="windowsIntegration" /></div>
          <p className="muted help-copy">Open files and folders in Code Hangar straight from File Explorer. Windows still decides your default apps.</p>
          {shellIntegration?.available ? (
            <>
              <label className="toggle-row" data-help="Adds Code Hangar to Open with for .md, .markdown and .mdx files. To make it the default, choose it in Windows Default Apps.">
                <input
                  type="checkbox"
                  checked={shellIntegration.markdownRegistered}
                  disabled={shellIntegrationBusy}
                  onChange={(event) => void updateShellIntegration(event.target.checked, shellIntegration.contextMenuRegistered)}
                />
                <span>Offer Code Hangar for Markdown files<small>Adds it to Open with. It doesn't make it the default.</small></span>
              </label>
              <label className="toggle-row" data-help="Adds Open in Code Hangar for text files and Open folder in Code Hangar for folders and folder backgrounds.">
                <input
                  type="checkbox"
                  checked={shellIntegration.contextMenuRegistered}
                  disabled={shellIntegrationBusy}
                  onChange={(event) => void updateShellIntegration(shellIntegration.markdownRegistered, event.target.checked)}
                />
                <span>Add to the right-click menu<small>For text files and folders, only for your Windows account. Turn it off any time.</small></span>
              </label>
              <label className="toggle-row" data-help="Starts Code Hangar hidden in the notification area when you sign in. It gently re-scans your project folders, changes no files and doesn't use the internet.">
                <input
                  type="checkbox"
                  checked={shellIntegration.runAtLogin}
                  disabled={shellIntegrationBusy || (shellIntegration.runAtLogin && !shellIntegration.runAtLoginOwnedByCurrentEdition)}
                  onChange={(event) => void updateBackgroundStartup(event.target.checked)}
                />
                <span>Start quietly with Windows<small>Runs in the tray, near the clock, and keeps your project list up to date.</small></span>
              </label>
              <div className="button-row compact">
                <button
                  type="button"
                  className="secondary-button"
                  disabled={shellIntegrationBusy || !shellIntegration.markdownRegistered}
                  onClick={() => void openWindowsDefaultApps()}
                  data-help={shellIntegration.markdownRegistered ? "Opens Windows Default apps, where you can choose Code Hangar for Markdown files." : "Turn on Offer Code Hangar for Markdown files first."}
                >
                  Open Windows Default Apps
                </button>
                <button
                  type="button"
                  className="secondary-button"
                  disabled={shellIntegrationBusy}
                  onClick={() => void refreshProjectsInBackground()}
                  data-help="Re-scans your active project folders in the background at Balanced speed, skipping any that are missing or empty. You can keep working."
                >
                  Refresh projects now
                </button>
              </div>
              <p className="muted help-copy">Closing the window keeps Code Hangar running in the tray. To quit, choose <strong>Exit Code Hangar</strong> in the tray menu.</p>
              {shellIntegration.runAtLogin && !shellIntegration.runAtLoginOwnedByCurrentEdition ? (
                <p className="muted help-copy">Windows starts a different installed version of Code Hangar{shellIntegration.runAtLoginOwnerExecutable ? ` (${shellIntegration.runAtLoginOwnerExecutable})` : ""}. Change this setting from that version.</p>
              ) : null}
              {!shellIntegration.ownedByCurrentEdition && shellIntegration.ownerExecutable ? (
                <p className="muted help-copy">These Windows entries belong to another installed version of Code Hangar. Changing a switch here moves them to this version.</p>
              ) : null}
            </>
          ) : (
            <p className="muted help-copy">Only available in the installed Windows app.</p>
          )}
          {shellIntegrationError ? <p className="scan-error">{shellIntegrationError}</p> : null}
        </div>
        {mutationAvailable ? <CliToolQuestionCard /> : null}
        {InternetUseCard && security?.activeFeatures.includes("agent_automation") ? <Suspense fallback={null}><InternetUseCard /></Suspense> : null}
      </div>
      <details className="settings-disclosure">
        <summary data-help="Shows how hard Code Hangar works your PC during big scans. Nothing changes until you pick a speed.">
          <span><strong>Speed and PC use</strong><small>Choose Balanced, Faster or Maximum for big scans.</small></span>
          <span className="summary-help" onClick={(event) => event.preventDefault()}><ConceptHelp concept="speedAndPcUse" /></span>
        </summary>
        <div className="dashboard-grid wide settings-system-grid settings-disclosure-grid">
        <div className="dashboard-card" data-help="Checks this PC's processor and memory to show what each speed uses. The check stays on this PC and doesn't read your projects.">
          <div className="card-title-row">
            <h3>This PC</h3>
            <button type="button" className="secondary-button" disabled={resourceProfileLoading} onClick={() => void loadSystemResourceProfile()} data-help="Reads this PC's processor and memory again and updates what each speed uses.">
              {resourceProfileLoading ? "Checking…" : "Check this PC"}
            </button>
          </div>
          {resourceProfileError ? <BackendMessageDetails className="scan-error" message={resourceProfileError} context={{ action: "check this PC" }} /> : null}
          {resourceProfile ? (
            <dl className="inspector-list small">
              {advancedMode ? (
                <>
                  <dt>Logical processors</dt>
                  <dd>{resourceProfile.logicalCpuCount}</dd>
                </>
              ) : null}
              <dt>Memory (RAM)</dt>
              <dd>{resourceProfile.totalMemoryBytes != null ? formatBytes(resourceProfile.totalMemoryBytes) : "Not known"}</dd>
              <dt>Free memory now</dt>
              <dd>{resourceProfile.availableMemoryBytes != null ? formatBytes(resourceProfile.availableMemoryBytes) : "Not known"}</dd>
              <dt>Graphics card</dt>
              <dd>{resourceProfile.gpuAcceleration}</dd>
            </dl>
          ) : (
            <p className="muted help-copy">Press Check this PC to see what each speed uses here. It reads the processor and memory, not your projects.</p>
          )}
        </div>
        <div className="dashboard-card resource-plan-card" data-help="What each speed uses for big scans started from now on: parallel readers and Windows priority.">
          <h3>Speed for big scans</h3>
          <p className="muted help-copy">Your choice stays until you change it. A scan that's already running keeps its readers, but its Windows priority follows your new choice.</p>
          <div className="resource-plan-list">
            {(resourceProfile?.plans ?? []).map((plan) => {
              const mode = asPerformanceMode(plan.mode);
              const active = mode === performanceMode;
              const label = mode ? performanceModeLabel(mode) : plan.label;
              return (
                <div className={`resource-plan-row ${active ? "active" : ""}`} key={plan.mode} data-help={performancePlanHelp(label, plan.cpuThreads, plan.processPriority)}>
                  <div>
                    <strong>{label}</strong>
                    <small>{plan.cpuThreads} parallel reader{plan.cpuThreads === 1 ? "" : "s"} · {capitalizeFirst(plan.processPriority)}{advancedMode ? ` · batch ${plan.scanBatchSize.toLocaleString()}` : ""}</small>
                    {advancedMode ? <small>Memory budget (a planning figure, not enforced): {plan.memoryBudgetBytes != null ? formatBytes(plan.memoryBudgetBytes) : "not known"}</small> : null}
                  </div>
                  <button type="button" disabled={!mode || active} onClick={() => mode ? choosePerformanceMode(mode) : undefined} data-help={!mode ? "This version of Code Hangar doesn't recognize this speed." : active ? `${label} is the speed in use now.` : `Switch to ${label}. It stays until you change it and applies to big scans started from now on.`}>
                    {active ? "In use" : "Use this speed"}
                  </button>
                </div>
              );
            })}
            {!resourceProfile && !resourceProfileLoading ? <p className="muted">Press Check this PC to see what each speed uses.</p> : null}
          </div>
        </div>
        </div>
      </details>
      <details className="settings-disclosure">
        <summary data-help="Save a support file for troubleshooting, and see what Code Hangar's words mean. The support file leaves out your project names and file contents.">
          <span><strong>Support file and word list</strong><small>For troubleshooting, and for words you meet in Code Hangar.</small></span>
          <span className="summary-help" onClick={(event) => event.preventDefault()}><ConceptHelp concept="supportFile" /></span>
        </summary>
        <div className="settings-disclosure-body">
          <SettingsDiagnosticsExportCard />
          <SettingsGlossaryCard />
        </div>
      </details>
    </section>
  );
}

function asPerformanceMode(mode: string): PerformanceMode | null {
  if (mode === "balanced" || mode === "priority" || mode === "max") return mode;
  return null;
}

// Mode keys stay "balanced" / "priority" / "max"; only the words people read
// follow the voice guide: Balanced · Faster · Maximum (uses all CPU).
function performanceModeLabel(mode: PerformanceMode) {
  switch (mode) {
    case "max":
      return "Maximum (uses all CPU)";
    case "priority":
      return "Faster";
    default:
      return "Balanced";
  }
}

function performancePlanHelp(label: string, cpuThreads: number, processPriority: string) {
  // processPriority is the backend's own phrase, e.g. "normal Windows priority".
  return `${label}: new big scans use ${cpuThreads} parallel reader${cpuThreads === 1 ? "" : "s"}, with ${processPriority}.`;
}

function capitalizeFirst(text: string) {
  return text ? `${text.charAt(0).toUpperCase()}${text.slice(1)}` : text;
}

/** Plain internet fact for System, from the running backend's features, not from the frontend alone. */
function systemInternetFact(security: SecurityStatus | null) {
  if (!security) return "Checking…";
  if (connectorFrontendBuild && security.activeFeatures.includes("agent_automation")) {
    return "Only after you allow it: the first time Code Hangar would go online, Windows asks you. After that, only when you send something to an online AI service you set up. AI on this PC never needs it.";
  }
  // The words `the interface wording contract` requires for this edition (row for
  // `crates/hangar-security/src/lib.rs:12-17`). They say what Code Hangar itself does and what
  // the person's own started code may do, instead of promising the whole PC is offline.
  return "Code Hangar itself does not connect to the internet. A project check or installed tool you explicitly start can run its own code and may connect under your computer's network rules.";
}

function systemConnectionsFact(security: SecurityStatus | null) {
  if (!security) return "Checking…";
  if (connectorFrontendBuild && security.activeFeatures.includes("agent_automation")) {
    return "AI apps and tools on this PC can connect only after you allow them. Nothing outside this PC can connect.";
  }
  return "Other programs can't connect to Code Hangar.";
}
