import { useEffect, useMemo, useState, type CSSProperties } from "react";
import { Activity, ArrowRight, CheckCircle2, FileDiff, FileText, FolderOpen, Inbox, ListChecks, RefreshCw } from "lucide-react";
import { api } from "../api";
import { appMeta, displayAppText } from "../app-meta";
import { ConceptHelp } from "../BeginnerHelp";
import { Term } from "../Term";
import { TERM_HELP } from "../termHelp";
import { sessionsSinceReview, undatedSessionsNeedReview } from "../reviewCheckpoint";
import type { AdapterSummary, DashboardSummary, FileChangeEvent, GitRepoSummary, ProjectReviewCheckpoint, ProjectSummary, SessionDiscoveryCandidate, WatcherStatus } from "../types";
import { CountUp } from "../ui";
import { fileChangeCapabilityLabel, type CapabilityCheckState } from "../capabilityPresentation";

export function OverviewView({
  showFlow,
  selectedProjectId,
  firstScanJustFinished = false,
  realProjectCount,
  mutationAvailable,
  mutationCapabilityCheck = "ready",
  dashboard,
  watcherStatus,
  dashboardLoading,
  dashboardError = null,
  onRetryDashboard,
  gitStatus,
  adapters,
  demosVisible,
  demoPreference,
  reduceMotion,
  formatBytes,
  formatOptionalBytes,
  onOpenProject,
  onAddProjects,
  onSetShowDemoProjects,
  onOpenScanFolders,
  onUnderstandProject,
  onOpenSafeManage,
  reviewProjectGroups,
  reviewInventoryState,
  reviewInventoryRefreshing,
  reviewInventoryError,
  onRefreshReviewInventory,
  onOpenRecap,
  onOpenProjectRecap,
  onOpenProjectSpace,
  catalogOpen = true
}: {
  showFlow: boolean;
  /** False while Code Hangar is still opening the project list at startup. */
  catalogOpen?: boolean;
  selectedProjectId: number | null;
  /** Open my projects on the Find all my projects end card was just pressed. */
  firstScanJustFinished?: boolean;
  realProjectCount: number;
  mutationAvailable: boolean;
  mutationCapabilityCheck?: CapabilityCheckState;
  dashboard: DashboardSummary | null;
  watcherStatus: WatcherStatus | null;
  dashboardLoading: boolean;
  /** The last count failed; it is not retried on its own until Retry or a new scan. */
  dashboardError?: string | null;
  onRetryDashboard?: () => void;
  gitStatus: GitRepoSummary | null;
  adapters: AdapterSummary[];
  demosVisible: boolean;
  demoPreference: boolean | null;
  reduceMotion: boolean;
  formatBytes: (value: number) => string;
  formatOptionalBytes: (value?: number | null) => string;
  onOpenProject: (projectId: number) => void;
  onAddProjects: () => void;
  onSetShowDemoProjects: (show: boolean) => void;
  onOpenScanFolders: () => void;
  onUnderstandProject: () => void;
  onOpenSafeManage: () => void;
  reviewProjectGroups: ReviewProjectGroup[];
  reviewInventoryState: ReviewInventoryState;
  reviewInventoryRefreshing: boolean;
  reviewInventoryError: string | null;
  onRefreshReviewInventory: () => void;
  onOpenRecap: () => void;
  onOpenProjectRecap: (projectId: number) => void;
  /** Opens a project straight on its Disk space tab (the size chart's destination). */
  onOpenProjectSpace?: (projectId: number) => void;
}) {
  const openProjectSpace = onOpenProjectSpace ?? onOpenProject;
  const [footprintListOpen, setFootprintListOpen] = useState(false);
  const [inventoryDetailsOpen, setInventoryDetailsOpen] = useState(false);
  const [reviewCheckpoints, setReviewCheckpoints] = useState<ProjectReviewCheckpoint[]>([]);
  const [reviewInboxLoading, setReviewInboxLoading] = useState(true);
  const [reviewInboxError, setReviewInboxError] = useState<string | null>(null);
  const [reviewInboxRetry, setReviewInboxRetry] = useState(0);
  const [recentChanges, setRecentChanges] = useState<FileChangeEvent[]>([]);
  const [recentChangesLoading, setRecentChangesLoading] = useState(true);
  const [recentChangesError, setRecentChangesError] = useState<string | null>(null);
  const [recentChangesRetry, setRecentChangesRetry] = useState(0);
  const footprintSlices = useMemo(() => buildFootprintSlices(dashboard?.largestProjects ?? []), [dashboard?.largestProjects]);
  const recapStep = overviewRecapStep(selectedProjectId);
  const understandStep = overviewUnderstandProjectStep(selectedProjectId);
  const safeManageStep = overviewSafeManageStep(selectedProjectId);
  const inventoryHealth = overviewInventoryHealth(dashboard, watcherStatus, Boolean(dashboardError) && !dashboardLoading);
  const reviewInboxItems = useMemo(
    () => buildReviewInboxItems(reviewProjectGroups, reviewCheckpoints),
    [reviewCheckpoints, reviewProjectGroups]
  );
  const reviewInboxNewSessions = reviewInboxItems.reduce((total, item) => total + item.unreviewedCount, 0);
  const reviewInboxUnknownDates = reviewInboxItems.reduce((total, item) => total + item.unknownTimestampCount, 0);
  const reviewInventoryReady = reviewInventoryState === "fresh" || reviewInventoryState === "partial" || reviewInventoryState === "cached";

  useEffect(() => {
    if (!showFlow || !reviewInventoryReady) return;
    let current = true;
    setReviewInboxLoading(true);
    setReviewInboxError(null);
    void api.projectReviewCheckpoints()
      .then((checkpoints) => {
        if (current) setReviewCheckpoints(checkpoints);
      })
      .catch((reason: unknown) => {
        if (current) setReviewInboxError(String(reason));
      })
      .finally(() => {
        if (current) setReviewInboxLoading(false);
      });
    return () => { current = false; };
  }, [reviewInboxRetry, reviewInventoryReady, showFlow]);

  useEffect(() => {
    if (!showFlow) return;
    // Right after launch the project list is still opening: keep the loading line
    // and ask once it is open, instead of showing that wait as an error.
    if (!catalogOpen) {
      setRecentChangesLoading(true);
      setRecentChangesError(null);
      return;
    }
    let current = true;
    let timer: number | null = null;
    const load = (showLoading: boolean) => {
      if (showLoading) setRecentChangesLoading(true);
      setRecentChangesError(null);
      let nextMs = RECENT_CHANGES_REFRESH_MS;
      void api.recentFileChanges(null, 20)
        .then((changes) => {
          if (current) setRecentChanges(changes);
        })
        .catch((reason: unknown) => {
          if (!current) return;
          const failure = recentChangesFailure(reason);
          if (failure.kind === "wait") nextMs = failure.retryMs;
          else setRecentChangesError(failure.message);
        })
        .finally(() => {
          if (!current) return;
          // Still opening: stay on "Loading recent changes…" and try again shortly.
          if (nextMs === RECENT_CHANGES_REFRESH_MS) setRecentChangesLoading(false);
          timer = window.setTimeout(() => load(false), nextMs);
        });
    };
    load(true);
    return () => {
      current = false;
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [catalogOpen, recentChangesRetry, showFlow]);

  const readyProject = showFlow
    ? overviewReadyProject({
      realProjectCount,
      selectedProjectId,
      firstScanJustFinished,
      inboxSettled: reviewInventoryReady && !reviewInboxLoading && !reviewInboxError,
      reviewedProjectCount: reviewCheckpoints.length,
      inboxItems: reviewInboxItems
    })
    : null;
  const staleBreakdown = overviewStaleBreakdown(watcherStatus);

  return (
    <>
      {realProjectCount === 0 ? (
        <div className="welcome-card" data-help="Add folders from this PC to use Code Hangar with your own projects. The example projects are only there to try things out.">
          <div>
            <span>Get started</span>
            <h3>Add your projects</h3>
            <p>Add the projects you worked on with your AI tools. Your files don’t change unless you confirm.</p>
          </div>
          <div className="welcome-actions">
            <button type="button" className="action-button" onClick={onAddProjects} data-help="Find the projects your AI apps know about, or search a folder or drive. Scanning reads file names, sizes and dates, and the text of project docs for Search inside files. It changes nothing, and nothing leaves your PC.">
              <FolderOpen size={16} />
              Add projects
            </button>
            <button type="button" className="secondary-button" onClick={() => onSetShowDemoProjects(!demosVisible)} data-help="Show or hide the built-in example projects in the sidebar. This only changes what Code Hangar shows.">
              {demosVisible ? "Hide example projects" : "Show example projects"}
            </button>
            <small>{demoPreference === null ? "Example projects show until you add your own." : demoPreference ? "Example projects stay shown until you hide them." : "Example projects stay hidden until you show them."}</small>
          </div>
        </div>
      ) : null}

      {readyProject ? (
        <div className="welcome-card overview-ready-card" data-help="A shortcut to the project your AI tools worked on most recently. It goes away once you mark a project as reviewed.">
          <div>
            <span>Your projects are ready</span>
            <h3>Start with {readyProject.name}</h3>
            <p>Your AI tools worked on it most recently. See what they changed, or read the docs that explain it.</p>
          </div>
          <div className="welcome-actions">
            <button type="button" className="action-button" onClick={() => onOpenProjectRecap(readyProject.id)} data-help={`Open What changed for ${readyProject.name}. It lists the edits your AI tools recorded. Nothing is run.`}>
              <FileDiff size={16} />
              See what changed
            </button>
            <button type="button" className="secondary-button" onClick={() => onOpenProject(readyProject.id)} data-help={`Open the project docs of ${readyProject.name}: README, AGENTS.md and other files that explain it.`}>
              <FileText size={16} />
              Read project docs
            </button>
          </div>
        </div>
      ) : null}

      {showFlow ? (
        <div className="overview-flow" data-help="Start here: see what changed, understand the code, then check what you could clean up.">
          <div>
            <span>Where to start</span>
            <h3>{mutationAvailable ? "Pick a project, see what changed, then check what you could clean up." : "Pick a project, see what changed, then see what cleanup would affect."}</h3>
            <p>{overviewFlowSafetyCopy(mutationAvailable, mutationCapabilityCheck)}</p>
          </div>
          <div className="flow-step-grid">
            <button type="button" onClick={onOpenRecap} data-help={recapStep.help}>
              <FileDiff size={16} />
              <strong>{recapStep.label}</strong>
              <small>{recapStep.detail}</small>
            </button>
            <button type="button" disabled={!understandStep.enabled} onClick={onUnderstandProject} data-help={understandStep.help}>
              <FileText size={16} />
              <strong>{understandStep.label}</strong>
              <small>{understandStep.detail}</small>
            </button>
            <button type="button" disabled={!safeManageStep.enabled} onClick={onOpenSafeManage} data-help={safeManageStep.help}>
              <ListChecks size={16} />
              <strong>{safeManageStep.label}</strong>
              <small>{safeManageStep.detail}</small>
            </button>
          </div>
        </div>
      ) : null}

      <OverviewScanStatus
        dashboard={dashboard}
        dashboardLoading={dashboardLoading}
        dashboardError={dashboardError}
        onRetryDashboard={onRetryDashboard}
        watcherStatus={watcherStatus}
        gitStatus={gitStatus}
        adapters={adapters}
        reduceMotion={reduceMotion}
        inventoryHealth={inventoryHealth}
        staleBreakdown={staleBreakdown}
        detailsOpen={inventoryDetailsOpen}
        onToggleDetails={() => setInventoryDetailsOpen((open) => !open)}
        onOpenScanFolders={onOpenScanFolders}
      />

      {showFlow ? (
        <div className="dashboard-card review-inbox" data-help="Projects with AI conversations newer than your last Mark as reviewed. Opening one shows What changed for that project.">
          <div className="overview-recap-heading">
            <Inbox size={18} />
            <div>
              <span>New AI work to review</span>
              <div className="heading-with-help">
                <h3>{reviewInboxTitle(reviewInventoryState, reviewInventoryRefreshing, reviewInboxLoading, reviewInboxError, reviewInboxNewSessions, reviewInboxUnknownDates)}</h3>
                <ConceptHelp concept="whatChanged" />
              </div>
              <p>Projects where your AI tools did new work since you <Term help={TERM_HELP.lastReviewed}>last reviewed</Term> them. Open one to see exactly what changed.</p>
            </div>
            <div className="review-inbox-actions">
              {reviewInventoryState !== "fresh" || reviewInventoryRefreshing || reviewInventoryError ? (
                <button type="button" className="secondary-button compact" disabled={reviewInventoryRefreshing} onClick={onRefreshReviewInventory} data-help="Look again for the conversations your AI apps saved on this PC. Nothing is sent anywhere.">
                  {reviewInventoryRefreshing ? "Looking…" : "Find AI conversations"}
                </button>
              ) : null}
              {reviewInboxError ? <button type="button" className="secondary-button compact" onClick={() => setReviewInboxRetry((value) => value + 1)} data-help="Load your saved review marks again. Nothing else changes.">Try again</button> : null}
            </div>
          </div>
          {reviewInventoryState === "partial" || reviewInventoryState === "cached" || reviewInventoryState === "unavailable" || reviewInventoryError ? (
            <div className="review-inbox-clear review-inbox-refresh" role={reviewInventoryError ? "alert" : "status"}>
              <RefreshCw size={17} />
              <span>
                <strong>{reviewInventoryState === "partial" ? "Some conversations couldn’t be read" : reviewInventoryState === "cached" ? "This list may be out of date" : "Your AI conversations haven’t loaded yet"}</strong>
                <small>{reviewInventoryError
                  ? `Couldn’t refresh the conversation list: ${reviewInventoryError}`
                  : reviewInventoryState === "partial"
                    ? "What’s listed is real, but some conversations may be missing, so an empty list doesn’t mean there’s nothing new. Press Find AI conversations to try again."
                    : "Press Find AI conversations to refresh. Until then, an empty list doesn’t mean there’s nothing new."}</small>
              </span>
            </div>
          ) : null}
          {reviewInventoryReady && !reviewInboxLoading && !reviewInboxError && reviewInboxItems.length > 0 ? (
            <div className="review-inbox-list">
              {reviewInboxItems.slice(0, 6).map((item) => (
                <button type="button" key={item.project.id} onClick={() => onOpenProjectRecap(item.project.id)} data-help={`Open What changed for ${item.project.name}, starting from your last review.`}>
                  <span className="review-inbox-project"><strong>{item.project.name}</strong><small>{reviewInboxItemDetail(item)}</small></span>
                  <span className="review-inbox-time">{item.latestModifiedMs == null ? "No date" : new Date(item.latestModifiedMs).toLocaleString()}</span>
                  <ArrowRight size={15} />
                </button>
              ))}
              {reviewInboxItems.length > 6 ? <small className="review-inbox-overflow">{reviewInboxItems.length - 6} more project{reviewInboxItems.length - 6 === 1 ? " has" : "s have"} new AI work.</small> : null}
            </div>
          ) : null}
          {reviewInventoryState === "fresh" && !reviewInventoryRefreshing && !reviewInboxLoading && !reviewInboxError && !reviewInventoryError && reviewInboxItems.length === 0 ? (
            <div className="review-inbox-clear"><CheckCircle2 size={17} /><span><strong>You’re all caught up</strong><small>Nothing new since your last review. To look again, open any project’s What changed tab.</small></span></div>
          ) : null}
        </div>
      ) : null}

      {showFlow ? (
        <div className="dashboard-card" data-help="Changes Code Hangar noticed in your project folders while it was running. It keeps file names and dates, not contents, and never says which app made a change.">
          <div className="overview-recap-heading">
            <Activity size={18} />
            <div>
              <span>Recent file changes</span>
              <div className="heading-with-help">
                <h3>{recentChangesLoading && recentChanges.length === 0 ? "Loading recent changes…" : `${recentChanges.length} recent file change${recentChanges.length === 1 ? "" : "s"}`}</h3>
                <ConceptHelp concept="recentFileChanges" />
              </div>
              <p>Files added, edited or deleted since each project’s <Term help={TERM_HELP.firstScan}>first scan</Term>.</p>
            </div>
            <button type="button" className="secondary-button compact" disabled={recentChangesLoading} onClick={() => setRecentChangesRetry((value) => value + 1)} data-help="Load the latest file changes again. Nothing is scanned or changed.">
              <RefreshCw size={14} /> {recentChangesLoading ? "Refreshing…" : "Refresh"}
            </button>
          </div>
          {recentChangesError ? <p className="scan-error">Couldn’t load recent changes: {recentChangesError}</p> : null}
          {!recentChangesLoading && !recentChangesError && recentChanges.length === 0 ? (
            <div className="review-inbox-clear">
              <CheckCircle2 size={17} />
              <span><strong>No changes since the first scan</strong><small>New changes appear here while Code Hangar is running.</small></span>
            </div>
          ) : null}
          {recentChanges.length > 0 ? (
            <div className="review-inbox-list">
              {recentChanges.slice(0, 8).map((change) => (
                <button type="button" key={change.id} onClick={() => onOpenProject(change.projectId)} data-help={`Open ${change.projectName}. Opening it only reads it.`}>
                  <span className="review-inbox-project">
                    <strong>{fileChangeLabel(change)} · {change.displayName}</strong>
                    <small data-help="“Used with” shows which apps use the project, not which one made the change.">{change.projectName} · {fileChangeContext(change)}</small>
                  </span>
                  <span className="review-inbox-time">{formatObservedAt(change.observedAt)}</span>
                  <ArrowRight size={15} />
                </button>
              ))}
              {recentChanges.length > 8 ? <small className="review-inbox-overflow">{recentChanges.length - 8} more recent change{recentChanges.length - 8 === 1 ? "" : "s"} not shown.</small> : null}
            </div>
          ) : null}
        </div>
      ) : null}

      {dashboard?.largestProjects.length ? (
        <div className="dashboard-card" data-help="Space on disk for each project. If a scan didn’t finish, the real size may be larger.">
          <div className="heading-with-help">
            <h3>Largest projects</h3>
            <ConceptHelp concept="space" />
          </div>
          <p className="muted help-copy">About how much space each project takes on disk. Smaller ones are grouped as Other.</p>
          <div className="footprint-overview">
            <FootprintDonut
              slices={footprintSlices}
              formatBytes={formatBytes}
              onOpenProject={openProjectSpace}
              onOpenOther={() => setFootprintListOpen(true)}
            />
            <div className="footprint-summary-list">
              {footprintSlices.map((slice) => (
                <button
                  className="footprint-legend-row"
                  type="button"
                  key={slice.key}
                  style={{ "--slice-color": slice.color } as CSSProperties}
                  onClick={() => slice.projectId ? openProjectSpace(slice.projectId) : setFootprintListOpen(true)}
                  data-help={slice.projectId ? `Open the Disk space tab of ${slice.name}.` : "Show the full list, including the smaller projects grouped as Other."}
                >
                  <span className="slice-dot" />
                  <strong>{slice.name}</strong>
                  <small title={slice.partial ? "Not fully scanned. The real size may be larger." : undefined}>
                    {footprintShareLabel(slice.percent, slice.bytes)} · {formatBytes(slice.bytes)}{slice.partial ? "+" : ""}
                  </small>
                </button>
              ))}
            </div>
          </div>
          <button type="button" className="secondary-button compact" aria-expanded={footprintListOpen} onClick={() => setFootprintListOpen((open) => !open)} data-help="Show or hide every project, ranked by space on disk.">
            {footprintListOpen ? "Hide the list" : "Show all projects"}
          </button>
          {footprintListOpen ? (
            <div className="largest-list footprint-tree-list" data-help="Every project ranked by space on disk. Click one to open its Disk space tab. A + means it wasn’t fully scanned, so it may be bigger.">
              {dashboard.largestProjects.map((project, index) => (
                <button className="largest-row button-row" type="button" key={project.projectId} data-help={`Open the Disk space tab of ${project.name}.`} onClick={() => openProjectSpace(project.projectId)}>
                  <strong>{index + 1}. {project.name}</strong>
                  <span title={project.footprintPartial ? "Not fully scanned. The real size may be larger." : undefined}>
                    {formatOptionalBytes(project.physicalBytes ?? project.allocatedBytes ?? project.apparentBytes)}
                    {project.footprintPartial ? "+ on disk" : " on disk"}
                  </span>
                  <span title={project.footprintPartial ? "Not fully scanned. The real size may be larger." : undefined}>
                    {formatBytes(project.apparentBytes)}
                    {project.footprintPartial ? "+ total file size" : " total file size"}
                  </span>
                </button>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}
    </>
  );
}

// The one-line scan status and, behind Details, the counts it summarises.
function OverviewScanStatus({
  dashboard,
  dashboardLoading,
  dashboardError,
  onRetryDashboard,
  watcherStatus,
  gitStatus,
  adapters,
  reduceMotion,
  inventoryHealth,
  staleBreakdown,
  detailsOpen,
  onToggleDetails,
  onOpenScanFolders
}: {
  dashboard: DashboardSummary | null;
  dashboardLoading: boolean;
  dashboardError: string | null;
  onRetryDashboard?: () => void;
  watcherStatus: WatcherStatus | null;
  gitStatus: GitRepoSummary | null;
  adapters: AdapterSummary[];
  reduceMotion: boolean;
  inventoryHealth: ReturnType<typeof overviewInventoryHealth>;
  staleBreakdown: string | null;
  detailsOpen: boolean;
  onToggleDetails: () => void;
  onOpenScanFolders: () => void;
}) {
  return (
    <>
      <div className={`dashboard-card overview-scan-status ${inventoryHealth.tone}`} data-help="Whether Code Hangar’s list of your project folders matches what’s on disk. Scanning reads file details and the text of project docs, and changes nothing.">
        <div className="card-title-row">
          <div className="heading-with-help">
            <h3>{inventoryHealth.eyebrow}</h3>
          </div>
          {!dashboardLoading || dashboard ? (
            <button type="button" className="secondary-button compact" aria-expanded={detailsOpen} onClick={onToggleDetails} data-help="Show the counts behind this status, Git on this PC and the built-in file recognisers.">
              {detailsOpen ? "Hide details" : "Details"}
            </button>
          ) : null}
        </div>
        <p className="overview-scan-status-line" data-help={inventoryHealth.help}>
          <strong>{inventoryHealth.title}</strong>
          <span>{staleBreakdown ?? inventoryHealth.detail}</span>
          {dashboardError && onRetryDashboard ? (
            <button type="button" className="secondary-button slim" disabled={dashboardLoading} onClick={onRetryDashboard} data-help={dashboardError}>
              Retry
            </button>
          ) : null}
          {watcherStatus && watcherStatus.staleProjects > 0 ? (
            <button type="button" className="secondary-button slim" onClick={onOpenScanFolders} data-help="Open Settings › Project folders, where you can re-scan changed folders, check missing ones or pause folders you no longer need.">
              Open project folders
            </button>
          ) : null}
        </p>
        {detailsOpen ? (
          <>
            <div className={`overview-health-strip ${inventoryHealth.tone}`} data-help={inventoryHealth.help}>
              <div className="overview-health-primary">
                <span>{inventoryHealth.eyebrow}</span>
                <strong>{inventoryHealth.title}</strong>
                <small>{inventoryHealth.detail}</small>
              </div>
              <div className="overview-health-track" aria-hidden="true">
                <span style={{ width: `${inventoryHealth.progress}%` }} />
              </div>
              <div className="overview-health-facts">
                {inventoryHealth.facts.map((fact) => (
                  <span key={fact.label}>
                    <strong><CountUp value={fact.value} reduceMotion={reduceMotion} /></strong>
                    <small>{fact.label}</small>
                  </span>
                ))}
              </div>
            </div>
            <div className="dashboard-grid">
              <Metric label="Projects" value={dashboard?.totalProjects ?? 0} help="Folders you’ve added to Code Hangar. Each one is a project." reduceMotion={reduceMotion} />
              <Metric label="Files and folders" value={dashboard?.totalItems ?? 0} help="Every file and folder in Code Hangar’s list. The list holds names, sizes and dates, plus the text of project docs for Search inside files. It isn’t a copy of your files." reduceMotion={reduceMotion} />
              <Metric label="Project docs" value={dashboard?.contextFiles ?? 0} help="Files that explain a project, like README, AGENTS.md, CLAUDE.md, docs and rules." reduceMotion={reduceMotion} />
              <Metric label="Searchable by content" value={dashboard?.indexedDocuments ?? 0} help="Project docs and Markdown files whose text Search inside files can match. Other files, and ones that are private, protected or over 1 MB, aren’t searched by their text." reduceMotion={reduceMotion} />
              <Metric label="Protected files" value={dashboard?.protectedFiles ?? 0} help="Files and folders under protection rules. Their contents stay hidden from preview and search; names and sizes still show." reduceMotion={reduceMotion} />
              <Metric label="Not fully scanned" value={dashboard?.partialItems ?? 0} help="Folders where a scan stopped, was cancelled or hit a safety limit. Their sizes are at least what’s shown until a scan finishes." reduceMotion={reduceMotion} />
              <Metric label="Not searchable by content" value={dashboard?.nonIndexedItems ?? 0} help="Files whose text Search inside files can’t match. Only project docs and Markdown files are searched by their text, never private or protected ones, or any over 1 MB." reduceMotion={reduceMotion} />
              <Metric label="Private files" value={dashboard?.sensitiveFiles ?? 0} help="Files whose name or place looks like it holds passwords or keys, like .env. Their contents stay hidden." reduceMotion={reduceMotion} />
              <Metric label="Project folders" value={dashboard?.scanRoots ?? 0} help="Folders you, or Find projects, added. Each one is a project in the sidebar." reduceMotion={reduceMotion} />
              <div className="metric-row" data-help="Whether your project folders still match their last scan.">
                <span>Matches last scan</span>
                <strong className="metric-text-value">{dashboard?.staleOrDirty ?? "not checked yet"}</strong>
              </div>
            </div>
          </>
        ) : null}
      </div>
      {detailsOpen ? (
        <>
            <div className="dashboard-card" data-help="Git details come from the .git folders on this PC. Code Hangar only runs Git commands that read, and never contacts a server.">
              <div className="heading-with-help">
                <h3>Git on this PC</h3>
                <ConceptHelp concept="git" />
              </div>
              <p className="muted help-copy">Read from the .git folders on this PC. Code Hangar only runs Git commands that read, and never contacts a Git server.</p>
              <dl className="inspector-list small">
                <dt>Projects</dt>
                <dd>{dashboard?.gitProjects ?? 0} with Git</dd>
                <dt>Current branch</dt>
                <dd>{gitStatus?.hasGit ? gitStatus.currentBranch ?? "no branch (detached)" : "No Git in the selected project"}</dd>
              </dl>
            </div>
            <div className="dashboard-card" data-help="Built-in rules that recognise Git projects, project docs and model files from the file details Code Hangar already has. They never run project code or go online.">
              <h3>Built-in file recognisers</h3>
              <p className="muted help-copy">{adapters.length} built-in recogniser{adapters.length === 1 ? "" : "s"} · {dashboard?.adaptersNeedingReview ?? 0} to check. They help Code Hangar explain projects. They never change them.</p>
              {adapters.length ? (
                <div className="adapter-list">
                  {adapters.map((adapter) => (
                    <div className="adapter-row" key={adapter.id} data-help={`${detectorLabel(adapter)}: ${detectorDescription(adapter)}`}>
                      <strong>{detectorLabel(adapter)}</strong>
                      <span>{detectorDescription(adapter)}</span>
                      <small>{adapter.enabled ? "On" : "Off"}</small>
                    </div>
                  ))}
                </div>
              ) : null}
            </div>
        </>
      ) : null}
    </>
  );
}

export interface ReviewProjectGroup {
  project: ProjectSummary;
  sessions: SessionDiscoveryCandidate[];
}

export interface ReviewInboxItem {
  project: ProjectSummary;
  unreviewedCount: number;
  unknownTimestampCount: number;
  latestModifiedMs: number | null;
  hasCheckpoint: boolean;
}

export function buildReviewInboxItems(
  groups: ReviewProjectGroup[],
  checkpoints: ProjectReviewCheckpoint[]
): ReviewInboxItem[] {
  const checkpointByProject = new Map(checkpoints.map((checkpoint) => [checkpoint.projectId, checkpoint]));
  return groups
    .map(({ project, sessions }): ReviewInboxItem => {
      const checkpoint = checkpointByProject.get(project.id);
      const sessionsForReview = sessionsSinceReview(sessions, checkpoint);
      const datedForReview = checkpoint
        ? sessionsForReview.filter((session) => session.modifiedMs != null)
        : sessionsForReview;
      const unknownTimestampCount = checkpoint && undatedSessionsNeedReview(sessions, checkpoint)
        ? sessionsForReview.filter((session) => session.modifiedMs == null).length
        : 0;
      const latestModifiedMs = datedForReview.reduce<number | null>((latest, session) => {
        if (session.modifiedMs == null) return latest;
        return latest == null ? session.modifiedMs : Math.max(latest, session.modifiedMs);
      }, null);
      return {
        project,
        unreviewedCount: datedForReview.length,
        unknownTimestampCount,
        latestModifiedMs,
        hasCheckpoint: Boolean(checkpoint)
      };
    })
    .filter((item) => item.unreviewedCount > 0 || item.unknownTimestampCount > 0)
    .sort((left, right) =>
      (right.latestModifiedMs ?? -1) - (left.latestModifiedMs ?? -1)
      || left.project.name.localeCompare(right.project.name)
    );
}

export function reviewInboxTitle(
  inventoryState: ReviewInventoryState,
  inventoryRefreshing: boolean,
  checkpointLoading: boolean,
  checkpointError: string | null,
  unreviewedCount: number,
  unknownTimestampCount: number
) {
  if (inventoryState === "restoring" || (inventoryState === "unavailable" && inventoryRefreshing)) return "Loading your AI conversations…";
  if (inventoryState === "unavailable") return "Your AI conversations aren’t available right now";
  if (inventoryRefreshing) return inventoryState === "cached"
    ? "Refreshing your saved conversation list…"
    : "Looking for AI conversations…";
  if (checkpointLoading) return "Checking what you’ve already reviewed…";
  if (checkpointError) return "Couldn’t load your review marks";
  // A list with unreadable conversations is never an all-clear, even when it is empty.
  if (inventoryState === "partial") return "Some conversations couldn’t be read. Here’s what was found.";
  if (inventoryState === "cached" && unreviewedCount === 0 && unknownTimestampCount === 0) return "This conversation list may be out of date";
  if (unreviewedCount > 0) {
    const undated = unknownTimestampCount > 0
      ? ` (${unknownTimestampCount} ${unknownTimestampCount === 1 ? "has" : "have"} no date)`
      : "";
    return `${unreviewedCount} new AI conversation${unreviewedCount === 1 ? "" : "s"} since you last reviewed${undated}${inventoryState === "cached" ? " · list may be out of date" : ""}`;
  }
  if (unknownTimestampCount > 0) {
    return `${unknownTimestampCount} AI conversation${unknownTimestampCount === 1 ? "" : "s"} with no date to look at`;
  }
  return "No new AI work since you last reviewed";
}

export type ReviewInventoryState = "restoring" | "fresh" | "partial" | "cached" | "unavailable";

export function reviewInboxItemDetail(item: ReviewInboxItem) {
  const dated = `${item.unreviewedCount} new conversation${item.unreviewedCount === 1 ? "" : "s"}`;
  const undated = item.unknownTimestampCount > 0
    ? `${item.unknownTimestampCount} with no date`
    : null;
  if (!item.hasCheckpoint) {
    return `Not reviewed yet · ${item.unreviewedCount} AI conversation${item.unreviewedCount === 1 ? "" : "s"}`;
  }
  return undated ? `${dated} · ${undated}` : dated;
}

/**
 * "Your projects are ready": after the first scans, before the person has
 * marked anything reviewed, point at the project with the newest AI work. It
 * shows right after Open my projects on the Find all my projects end card
 * (`firstScanJustFinished`, set for that one visit: by then the scan or the
 * tour has always selected a project), or on a later visit while no project is
 * selected. Real projects must exist, the conversation list must have loaded
 * and no review mark may have been saved yet.
 */
export function overviewReadyProject({
  realProjectCount,
  selectedProjectId,
  firstScanJustFinished = false,
  inboxSettled,
  reviewedProjectCount,
  inboxItems
}: {
  realProjectCount: number;
  selectedProjectId: number | null;
  firstScanJustFinished?: boolean;
  inboxSettled: boolean;
  reviewedProjectCount: number;
  inboxItems: ReviewInboxItem[];
}): ProjectSummary | null {
  if (selectedProjectId != null && !firstScanJustFinished) return null;
  if (realProjectCount === 0 || !inboxSettled || reviewedProjectCount > 0) return null;
  return inboxItems[0]?.project ?? null;
}

/** "2 changed since the last scan · 1 not found · 3 not scanned yet", or null when nothing is out of date. */
/** How often Recent file changes asks again while Overview is open. */
export const RECENT_CHANGES_REFRESH_MS = 15_000;
/** How soon it asks again while the project list is still opening at startup. */
export const RECENT_CHANGES_STARTUP_RETRY_MS = 1_000;

/**
 * A failed Recent file changes request. While the project list is still opening
 * (crates/hangar-api `db()` at startup) the request waits and tries again quietly:
 * that is part of starting up, not an error.
 */
export function recentChangesFailure(reason: unknown): { kind: "wait"; retryMs: number } | { kind: "error"; message: string } {
  const message = reason instanceof Error ? reason.message : String(reason);
  if (/still opening your project list/i.test(message)) return { kind: "wait", retryMs: RECENT_CHANGES_STARTUP_RETRY_MS };
  return { kind: "error", message };
}

export function overviewStaleBreakdown(watcherStatus: WatcherStatus | null): string | null {
  if (!watcherStatus || watcherStatus.staleProjects <= 0) return null;
  const count = (state: string) => watcherStatus.projects.filter((project) => project.state === state).length;
  const parts = [
    count("stale") > 0 ? `${count("stale")} changed since the last scan` : "",
    count("missing") > 0 ? `${count("missing")} not found` : "",
    count("needs_scan") > 0 ? `${count("needs_scan")} not scanned yet` : ""
  ].filter(Boolean);
  return parts.length ? `${parts.join(" · ")}.` : null;
}

export function overviewUnderstandProjectStep(selectedProjectId: number | null) {
  if (selectedProjectId != null) {
    return {
      enabled: true,
      label: "Understand the code",
      detail: "Read its project docs, then the files that matter.",
      help: "Open the project docs of the selected project. Opening a file only reads it."
    };
  }
  return {
    enabled: false,
    label: "Understand the code",
    detail: "Choose a project first to read its docs.",
    help: "Choose a project in the first step, then read its project docs."
  };
}

export function overviewRecapStep(selectedProjectId: number | null) {
  if (selectedProjectId != null) {
    return {
      label: "See what changed",
      detail: "Open What changed, starting from your last review.",
      help: "Shows the edits your AI tools recorded and the changes Git can see. Nothing is run."
    };
  }
  return {
    label: "Choose a project",
    detail: "Pick one in the sidebar to see its recent AI work.",
    help: "Jump to the project list in the sidebar so you can pick a project."
  };
}

export function overviewTweakStep(selectedProjectId: number | null, mutationAvailable: boolean) {
  if (selectedProjectId == null) {
    return {
      enabled: false,
      label: mutationAvailable ? "Make one safe change" : "Read one file",
      detail: "Choose a project first to open its files.",
      help: "Choose a project first, then open one of its files."
    };
  }
  if (mutationAvailable) {
    return {
      enabled: true,
      label: "Make one safe change",
      detail: "Open a file, then change one value in Values.",
      help: "Open Files. You see the exact change and confirm it, and a previous version is saved first."
    };
  }
  return {
    enabled: true,
    label: "Read one file",
    detail: "Open its source. This version of Code Hangar can’t edit files.",
    help: "Open Files to read the source. This read-only version of Code Hangar can’t change project files."
  };
}

export function overviewRecapQueueSessions(sessions: SessionDiscoveryCandidate[]) {
  return [...sessions]
    .sort((left, right) => (right.modifiedMs ?? 0) - (left.modifiedMs ?? 0))
    .slice(0, 3);
}

export function overviewFlowSafetyCopy(mutationAvailable: boolean, check: CapabilityCheckState = "ready") {
  if (check !== "ready") return `Reading projects and cleanup checks work now. ${fileChangeCapabilityLabel(mutationAvailable, check)}`;
  return mutationAvailable
    ? "Start with a project’s files and recent AI work."
    : "Start with a project’s files and recent AI work. This version can’t change project files.";
}

export function overviewSafeManageStep(selectedProjectId: number | null) {
  if (selectedProjectId != null) {
    return {
      enabled: true,
      label: "Review & clean",
      detail: "See what’s shared, private or used elsewhere.",
      help: "Open Review & clean and check this whole project. A whole-project check you already made is kept. Checking changes nothing."
    };
  }
  return {
    enabled: false,
    label: "Review & clean",
    detail: "Choose a project first to check it.",
    help: "Review & clean needs a project. Pick one in the sidebar, or use Choose a project."
  };
}

export function overviewInventoryHealth(dashboard: DashboardSummary | null, watcherStatus: WatcherStatus | null, loadFailed = false) {
  if (!dashboard && loadFailed) {
    return {
      tone: "attention" as const,
      eyebrow: "Scan status",
      title: "Couldn’t count your files",
      detail: "Nothing was changed. Press Retry to count again.",
      help: "Code Hangar couldn’t read the totals for your projects. It tries again by itself after the next scan.",
      progress: 0,
      facts: [] as { label: string; value: number }[]
    };
  }
  if (!dashboard) {
    return {
      tone: "loading" as const,
      eyebrow: "Scan status",
      title: "Counting your files…",
      detail: "You can keep working while this finishes.",
      help: "Code Hangar is adding up the files and folders in your projects.",
      progress: 14,
      facts: [
        { label: "Project folders", value: 0 },
        { label: "Out of date or missing", value: 0 },
        { label: "Not fully scanned", value: 0 }
      ]
    };
  }

  const staleRoots = Math.max(0, watcherStatus?.staleProjects ?? 0);
  const scanRoots = Math.max(0, dashboard.scanRoots);
  const partialItems = Math.max(0, dashboard.partialItems);
  const healthyRoots = Math.max(0, scanRoots - staleRoots);
  const progress = scanRoots > 0
    ? Math.max(4, Math.min(100, Math.round((healthyRoots / scanRoots) * 100)))
    : dashboard.totalProjects > 0
      ? 100
      : 0;

  if (staleRoots > 0) {
    return {
      tone: "attention" as const,
      eyebrow: "Scan status",
      title: `${staleRoots} project folder${staleRoots === 1 ? " is" : "s are"} out of date or missing`,
      detail: "Some changed since the last scan, some may be gone and some aren’t scanned yet. Re-scan them so the numbers are right.",
      help: "Out of date or missing mixes three causes: changed since the last scan, folder not found, and not scanned yet.",
      progress,
      facts: [
        { label: "Up to date", value: healthyRoots },
        { label: "Out of date or missing", value: staleRoots },
        { label: "Not fully scanned", value: partialItems }
      ]
    };
  }

  // Until the first folder check comes back (App polls a moment after start, and
  // keeps retrying if it fails), nobody knows whether the folders match their last
  // scan: that count is left out rather than shown as 0.
  const watcherKnown = watcherStatus !== null;
  const outOfDateFact = watcherKnown ? [{ label: "Out of date or missing", value: staleRoots }] : [];

  if (partialItems > 0) {
    return {
      tone: "attention" as const,
      eyebrow: "Scan status",
      title: `${partialItems} folder${partialItems === 1 ? " wasn’t" : "s weren’t"} fully scanned`,
      detail: "Their sizes and counts are at least what’s shown. The real numbers may be higher.",
      help: "A scan stopped, was cancelled or hit a safety limit in these folders, so their numbers are “at least”.",
      progress: 82,
      facts: [
        { label: "Project folders", value: scanRoots },
        ...outOfDateFact,
        { label: "Not fully scanned", value: partialItems }
      ]
    };
  }

  if (!watcherKnown) {
    return {
      tone: "loading" as const,
      eyebrow: "Scan status",
      title: "Checking your project folders for changes…",
      detail: "Until this finishes, Code Hangar can’t say whether they match their last scan. You can keep working.",
      help: "Code Hangar compares your project folders with their last scan. It only reads file details.",
      progress: 14,
      facts: [
        { label: "Project folders", value: scanRoots },
        { label: "Not fully scanned", value: partialItems }
      ]
    };
  }

  return {
    tone: "ready" as const,
    eyebrow: "Scan status",
    title: "Everything is up to date",
    detail: scanRoots > 0
      ? `All ${scanRoots} project folder${scanRoots === 1 ? " matches its" : "s match their"} last scan and ${scanRoots === 1 ? "was" : "were"} fully scanned.`
      : "Nothing is out of date or waiting for a scan.",
    help: "No project folder is out of date, missing, or not fully scanned.",
    progress: 100,
    facts: [
      { label: "Project folders", value: scanRoots },
      { label: "Out of date or missing", value: staleRoots },
      { label: "Not fully scanned", value: partialItems }
    ]
  };
}

// Dashboard metric card. Cached values paint immediately; CountUp only animates
// a later confirmed increase (for example after a completed scan).
function Metric({ label, value, help, reduceMotion }: { label: string; value: number; help: string; reduceMotion: boolean }) {
  return (
    <div className="metric-row" data-help={help}>
      <span>{label}</span>
      <strong><CountUp value={value} reduceMotion={reduceMotion} /></strong>
    </div>
  );
}

function fileChangeLabel(change: FileChangeEvent) {
  if (change.changeKind === "created") return "Added";
  if (change.changeKind === "modified") return "Edited";
  if (change.changeKind === "removed") return "Deleted";
  return change.changeKind.replaceAll("_", " ");
}

// Names the apps that use the project, never the one that made the change.
export function fileChangeContext(change: Pick<FileChangeEvent, "apps">) {
  if (change.apps.length === 0) return "No AI app lists this project";
  // The names the app list uses ("Antigravity", "Claude"), never the stored ids.
  const visible = change.apps.slice(0, 2).map(usedWithAppName).join(", ");
  const extra = change.apps.length > 2 ? ` +${change.apps.length - 2}` : "";
  return `Used with: ${visible}${extra}`;
}

function usedWithAppName(app: string) {
  const meta = appMeta(app);
  return meta.slug === "other" ? displayAppText(app) : meta.label;
}

function formatObservedAt(value: string) {
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? new Date(parsed).toLocaleString() : value;
}

interface FootprintSlice {
  key: string;
  name: string;
  bytes: number;
  /** A scan of this project (or of one grouped in Other) didn't finish, so the size is "at least". */
  partial: boolean;
  percent: number;
  color: string;
  projectId: number | null;
  start: number;
  end: number;
}

/**
 * A project's share of the space shown: "42%", "3.5%", and "<0.1%" for a share
 * too small to show in tenths. A project that takes space never reads "0.0%".
 */
export function footprintShareLabel(percent: number, bytes: number) {
  if (bytes > 0 && percent < 0.05) return "<0.1%";
  return `${percent.toFixed(percent >= 10 ? 0 : 1)}%`;
}

const FOOTPRINT_COLORS = ["#11675f", "#2f5d9f", "#8b5e00", "#8a3ffc", "#c2410c", "#667085"];

function projectFootprintBytes(project: DashboardSummary["largestProjects"][number]) {
  return Math.max(0, project.physicalBytes ?? project.allocatedBytes ?? project.apparentBytes ?? 0);
}

function buildFootprintSlices(projects: DashboardSummary["largestProjects"]): FootprintSlice[] {
  const top = projects.slice(0, 5);
  const otherBytes = projects.slice(5).reduce((sum, project) => sum + projectFootprintBytes(project), 0);
  const otherPartial = projects.slice(5).some((project) => Boolean(project.footprintPartial));
  const entries = [
    ...top.map((project) => ({
      key: String(project.projectId),
      name: project.name,
      bytes: projectFootprintBytes(project),
      partial: Boolean(project.footprintPartial),
      projectId: project.projectId
    })),
    ...(otherBytes > 0 ? [{ key: "other", name: "Other smaller projects", bytes: otherBytes, partial: otherPartial, projectId: null }] : [])
  ].filter((entry) => entry.bytes > 0);
  const total = entries.reduce((sum, entry) => sum + entry.bytes, 0) || 1;
  let cursor = -90;
  return entries.map((entry, index) => {
    const degrees = (entry.bytes / total) * 360;
    const slice = {
      ...entry,
      percent: (entry.bytes / total) * 100,
      color: FOOTPRINT_COLORS[index % FOOTPRINT_COLORS.length],
      start: cursor,
      end: cursor + degrees
    };
    cursor += degrees;
    return slice;
  });
}

function FootprintDonut({
  slices,
  formatBytes,
  onOpenProject,
  onOpenOther
}: {
  slices: FootprintSlice[];
  formatBytes: (value: number) => string;
  onOpenProject: (projectId: number) => void;
  onOpenOther: () => void;
}) {
  const total = slices.reduce((sum, slice) => sum + slice.bytes, 0);
  const anyPartial = slices.some((slice) => slice.partial);
  if (slices.length === 0) {
    return <div className="footprint-donut empty">No sizes yet. They appear after a scan.</div>;
  }
  return (
    <div className="footprint-donut" data-help="Click a slice to open that project’s Disk space tab. Other shows the full list.">
      <svg viewBox="0 0 180 180" role="img" aria-label="Largest projects by space on disk">
        {slices.map((slice) => (
          <path
            key={slice.key}
            d={donutSegmentPath(90, 90, 76, 42, slice.start, slice.end)}
            fill={slice.color}
            tabIndex={0}
            role="button"
            aria-label={`${slice.name}: ${slice.partial ? "at least " : ""}${formatBytes(slice.bytes)}`}
            onClick={() => slice.projectId ? onOpenProject(slice.projectId) : onOpenOther()}
            onKeyDown={(event) => {
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                slice.projectId ? onOpenProject(slice.projectId) : onOpenOther();
              }
            }}
          />
        ))}
      </svg>
      <div className="footprint-donut-center">
        <span>Total shown</span>
        <strong title={anyPartial ? "Not fully scanned. The real size may be larger." : undefined}>{formatBytes(total)}{anyPartial ? "+" : ""}</strong>
      </div>
    </div>
  );
}

function polarToCartesian(cx: number, cy: number, radius: number, angle: number) {
  const radians = (angle * Math.PI) / 180;
  return {
    x: cx + radius * Math.cos(radians),
    y: cy + radius * Math.sin(radians)
  };
}

function donutSegmentPath(cx: number, cy: number, outerRadius: number, innerRadius: number, startAngle: number, endAngle: number) {
  const safeEnd = endAngle - startAngle >= 359.99 ? startAngle + 359.99 : endAngle;
  const largeArc = safeEnd - startAngle > 180 ? 1 : 0;
  const outerStart = polarToCartesian(cx, cy, outerRadius, startAngle);
  const outerEnd = polarToCartesian(cx, cy, outerRadius, safeEnd);
  const innerStart = polarToCartesian(cx, cy, innerRadius, safeEnd);
  const innerEnd = polarToCartesian(cx, cy, innerRadius, startAngle);
  return [
    `M ${outerStart.x} ${outerStart.y}`,
    `A ${outerRadius} ${outerRadius} 0 ${largeArc} 1 ${outerEnd.x} ${outerEnd.y}`,
    `L ${innerStart.x} ${innerStart.y}`,
    `A ${innerRadius} ${innerRadius} 0 ${largeArc} 0 ${innerEnd.x} ${innerEnd.y}`,
    "Z"
  ].join(" ");
}

function detectorLabel(adapter: AdapterSummary) {
  if (adapter.name === "generic_git_project") return "Git projects";
  if (adapter.name === "generic_markdown_context") return "Project docs";
  if (adapter.name === "generic_model_workflow_assets") return "Models and workflows";
  return adapter.name.replace(/^generic_/, "").replaceAll("_", " ");
}

function detectorDescription(adapter: AdapterSummary) {
  if (adapter.name === "generic_git_project") return "Recognises the Git folders already on disk.";
  if (adapter.name === "generic_markdown_context") return "Finds README, AGENTS.md and other docs that explain a project.";
  if (adapter.name === "generic_model_workflow_assets") return "Labels model, workflow and dataset files so you can look at them.";
  return adapter.description;
}
