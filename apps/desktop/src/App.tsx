import { sessionCountLabel, sessionInventoryReportState, sessionListHeadingHelp, sessionListMayMissAfter } from "./sessionInventoryState";
import { discoverySummaryCounts } from "./discoveryCandidates";
import { JourneyNavigation, LOCAL_SETTINGS_HELP, PrimaryNavButtons, type NavCountBadge } from './PrimaryNavigation';
import { projectsInScan, scanTargetName, simpleScanReadout } from "./statusBarScan";
import { startupWaitDetail } from "./startupWait";
import {
  Activity,
  AlertTriangle,
  Archive,
  ArchiveRestore,
  ArrowLeft,
  ArrowRight,
  BookOpen,
  CheckCircle2,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Compass,
  Copy,
  Database,
  Sparkles,
  Wand2,
  Eye,
  FileText,
  Folder,
  FolderOpen,
  HardDrive,
  Home,
  History,
  Info,
  Keyboard,
  ListChecks,
  Menu as MenuIcon,
  MessageSquare,
  Moon,
  PanelLeft,
  Pin,
  PinOff,
  Plug,
  RefreshCcw,
  Search,
  Settings,
  Shield,
  SlidersHorizontal,
  Sun,
  TerminalSquare,
  X
} from "lucide-react";
import { isProjectListOpeningError } from "./projectListOpening";
import { Fragment, lazy, memo, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties, KeyboardEvent as ReactKeyboardEvent, MouseEvent, PointerEvent as ReactPointerEvent, ReactNode } from "react";
import type { DecisionContext } from "./views/SecondOpinionSlot";
import { listen } from "@tauri-apps/api/event";
import { deepScanSourceLabels } from "./addProjectsDialog";
import { api, hasTauriRuntime } from "./api";
import { MomentStack, useMoments } from "./moments";
import { SHRINK_SUGGESTION_DELAY_MS, ShrinkSuggestionCard, shrinkSuggestionActions } from "./shrinkSuggestion";
import type { ShrinkSuggestion } from "./types";
import { aiAppShowNote, requestShowPreviousVersions } from "./aiAppShows";
import { aiCompletionNotices, type AiWatchedRuns } from "./aiCompletionNotice";
import { AI_REQUESTS_CHANGED_EVENT, AI_SETUP_REQUEST_EVENT, aiExplainKey, useAiTasks, type AiSetupSection } from "./aiTasks";
import type { PerformanceMode } from "./api";
import {
  globalPaletteShortcut,
  paletteShortcutsBlocked,
  projectScopedCommandState,
  type PaletteCommand
} from "./commandPalette";
import { ContextMenu, contextMenuCoordinates, fileContextCapabilities, type ContextMenuItem } from "./ContextMenu";
import { explorerPathKey } from "./explorerPaths";
import { isMarkedLocation, locationHelp, locationPillLabel, markedOrNull, refreshSummary, type MarkedLocationStatus } from "./projectLocation";
import type { ContextMenuState } from "./ContextMenu";
import { createLearningSectionRefs, type LearningSection } from "./learningSectionFocus";
import { focusPageContent, replayFocusTarget, shouldFocusPageAfterPalette } from "./dialogFocus";
import { activeApplicationDialog } from "./useDialogFocusTrap";
import { focusOpenQuestion, moveActivityLabel, moveScopeFileCount, questionTitle, useNativeCloseGuard, viewerCloseDraftNames, type CloseBlocker } from "./useNativeCloseGuard";
import { RunningTasksButton } from "./RunningTasksButton";
import { ExplorerMeasureTasks } from "./ExplorerMeasureTasks";
import { openRunningTasks, RUNNING_TASKS_POINTER, useRunningTask, type RunningTaskActions, type RunningTaskSources } from "./runningTasks";
import { fileChangeCapabilityLabel, type CapabilityCheckState } from "./capabilityPresentation";
import {
  attemptDeepScanInventoryStart,
  DEEP_SCAN_STOPPED_NOTHING_ADDED,
  deepScanBuildProjectState,
  deepScanOutcomeFromScanState,
  deepScanStoppedWhileAddingNote,
  deepScanStoppingNote,
  deepScanTerminalPresentation
} from "./deepScanState";
import { codeFilesNotReadNote, sessionBytesForMatch, sessionFromSearchHit, sessionReloadForMatch, documentSearchCriteriaKey, duplicateSearchCriteriaKey, orphanSearchCriteriaKey, projectPickerInputStatus, resolveProjectPickerInput, retainRunningDuplicateConfirmations, scopeForDiscoveryEntry, scopeForDocumentSearchEntry } from "./documentSearch";
import { relinkDiscoveredSessions } from "./deepScanRelink";
import { draftQuestionName, fileDraftKey, hasDraftChanges } from "./fileDrafts";
import { confirmFileDraftDiscard, getFileDraftSnapshot, useFileDrafts } from "./fileDraftStore";
import { discardValueDrafts, getValueDraftSnapshot, useValueDraftSummaries } from "./valueDrafts";
import { catalogRemovalDraftCount } from "./catalogRemovalDrafts";
import { beginFileWrite, fileNameForWrite } from "./editLifecycle";
import type { DocumentSearchLevel, DocumentSearchScope } from "./documentSearch";
import { graphMapItemCounts, INITIAL_GRAPH_MAP_LIMIT, mergeBatchOutOfDateScans, nextGraphMapExpansionLimit } from "./graphMapExpansion";
import { loadRememberedFolders } from "./rememberedFolders";
import { clearLegacyLostPresets, createLostPresetSaveQueue, mergeLostPresets, parseLostPresets, readLegacyLostPresetState, type LostPreset } from "./lostPresets";
import { backupDisclosure, INTERRUPTED_DELETE_LATER, moveConfirmation, mutationMoveCompletionMessage, mutationMoveOutcome, pinFailureMessage, pinSuccessMessage, postActionHoverHelp, scanRootToggleFailureMessage, scanRootToggleMessage } from "./interactionFeedback";
import { retainedItemsPhrase } from "./cleanupScopeWords";
import { hasInterruptedDelete, interruptedDeletesOnly, interruptedDeleteTargetName, useReviewDelete } from "./useReviewDelete";
import { createProgressStallWatch, finalRemoveProgressSignature } from "./progressStall";
const ExplorerView = lazy(() => import("./views/ExplorerView").then((module) => ({ default: module.ExplorerView })));
const SessionCenterView = lazy(() => import("./views/SessionCenterView").then((module) => ({ default: module.SessionCenterView })));
const SessionDetailsPanel = lazy(() => import("./views/SessionCenterView").then((module) => ({ default: module.SessionDetailsPanel })));
const QuickOpenDialog = lazy(() => import("./views/AppDialogs").then((module) => ({ default: module.QuickOpenDialog })));
const CommandDialog = lazy(() => import("./views/AppDialogs").then((module) => ({ default: module.CommandDialog })));
const ShellDefaultGuideDialog = lazy(() => import("./views/AppDialogs").then((module) => ({ default: module.ShellDefaultGuideDialog })));
const ConfirmActionDialog = lazy(() => import("./views/AppDialogs").then((module) => ({ default: module.ConfirmActionDialog })));
import { FILE_INSPECTOR_CONTEXT, projectInspectorContext, projectViewUsesFileInspector } from "./projectInspector";
import { ProjectFlowContext, recapConversationKey, requestRecapConversation, type ProjectFlowActions } from "./projectFlow";
import { notInListReason } from "./disabledReasons";
import { COMMANDS_BUTTON_HELP, DETAILED_VIEW_SWITCH_LABEL, detailedViewSwitchHelp } from "./topbarControls";
import { EXAMPLES_HIDDEN_NO_PROJECTS_TEXT, compactSidebarProjects, composeQuickOpenResults, isDemoProject, onlyExampleProjects, onlyExampleProjectsText, orderSidebarProjects, projectSearchKeyAction, projectWatchLabel, resolveProjectScanState, shouldRenderProjectRow, shouldShowDemoProjects, starterQuickOpenResults, visibleProjectItems, visibleProjects, type QuickOpenSearchStatus } from "./projectVisibility";
import type { ProjectSort, ProjectStatusFilter } from "./projectVisibility";
import { hideRevealedPreview, refreshUnindexedPreview } from "./previewRefresh";
import { canFinishProjectRemoval, listRemovalOutcomeNote, projectRemovalAppNames, projectRemovalExecution, supportedRemovalAppNames, type ListRemovalChoice, type PendingProjectRemoval, type ProjectRemovalResult } from "./removeProjectDialog";
import { refreshCompletedMutationViews } from "./mutationFeedback";
import { backendErrorLine, backendErrorParagraph, backendErrorText, backendReasonLine, moveLeftEveryFileInPlace, presentBackendError, presentBackendMessage, savedDespiteError } from "./backendMessage";
import { CLI_SHORTCUT_COPY, cliShortcutPrimary, cliShortcutProjectHelp, cliShortcutStatus } from "./cliShortcut";
import { restoredProjectScanNote, scanRestoredProjects } from "./restoredProjectScan";
const RemoveProjectDialog = lazy(() => import("./views/RemoveProjectDialog").then((module) => ({ default: module.RemoveProjectDialog })));
const RemoveFromListDialog = lazy(() => import("./views/RemoveFromListDialog").then((module) => ({ default: module.RemoveFromListDialog })));
const AddProjectsDialog = lazy(() => import("./views/AddProjectsDialog").then((module) => ({ default: module.AddProjectsDialog })));
import { shouldDeferResidentUi } from "./residentStartup";
import { rememberStartOverNotice, startOverCancelMessage, startOverMoment, startOverWelcome, startOverWelcomeStep, takeStartOverNotice, type StartOverWelcome,unregisterProjectConfirmationMessage, unregisterRootConfirmationMessage } from "./settingsActions";
const StartOverDialog = lazy(() => import("./views/StartOverDialog").then((module) => ({ default: module.StartOverDialog })));
const ProjectCliToolsDialog = lazy(() => import("./views/ProjectCliToolsDialog").then((module) => ({ default: module.ProjectCliToolsDialog })));
import { INITIAL_CONTEXT_OPEN_OPTIONS, selectInitialContextFile } from "./projectAutoOpen";
import { formatScanDuration, scanProgressParts, shouldCelebrateStandaloneScan } from "./scanProgress";
import { mergeScanStatusSnapshot, scanStatusAnnouncementKind, scanStatusIsActive } from "./scanStatusStore";
import { disposeShellViewerSafely, shellOpenPreviewReadOwnsFocus, shellOpenRequestOwnsFocus, shellPreviewMode, shellScanFailedToOpen, shellScanIsPending } from "./shellOpen";
import { standaloneApi } from "./standalone/standaloneApi";
import { batchOwnership, folderChoiceRoute, inspectedRoute, openedProjectStatus, projectEditPendingReason, VIEWER_CLOSED_STATUS, VIEWER_DRAFTS_BLOCK_PROJECT_DRAFT, viewerExitQuestion, viewerFileName, viewerHandOffKept, viewerHandOffQuestion, viewerOpenStatus } from "./standalone/standaloneRouting";
import { viewerUnsavedFileNames } from "./standalone/standaloneSession";
import { encodingEditReason, textEncodingEditable } from "./standalone/textEncoding";
import { useStandaloneSession, type ViewerPathCheck } from "./standalone/useStandaloneSession";
import { enrichedSessionDisplayName, nextSessionPreviewLimit, sessionDisplayNameNeedsEnrichment, sessionPartShown } from "./session-transcript";
import { sessionAssociationHelpText, type SessionPreviewLoadKind } from "./sessionAssociation";
import { SIDEBAR_INDEPENDENT_SESSION_ITEM_LIMIT, compactSidebarSessionGroups, displayedSidebarSessionGroups, previewSidebarSessionItems } from "./sessionSidebar";
import type { SessionScope, SessionSort } from "./sessionSidebar";
import { appendFileHistoryEntry, discoverViewLabel, documentOpenHidesSidebar, documentOpenLayout, fileMembershipKey, focusedFileStatusIsRelevant, INITIAL_WORKSPACE_ROUTE, normalizeStartupPreferences, parseWorkspaceRoute, projectInspectorAutoCollapses, projectInspectorCollapsedForLayout, projectInspectorHostsAiExplain, projectSidebarCollapsedForLayout, sameWorkspaceRoute, SECTION_LABELS, settingsViewLabel, shouldRecordFileHistoryEntry, shouldRecordWorkspaceRoute, startupPaneCollapse, startupWorkspaceRoute, statusWithSidebarNote, workspaceCenterPaneIsCramped, workspaceRouteStatusText } from "./workspaceRoute";
import { workspaceSection } from "./workspaceJourney";
import type { DiscoverView, FileHistoryEntry, PrimaryView, ProjectView, RightPaneView, SettingsView, WorkspaceRoute } from "./workspaceRoute";
import { connectorSettingsProjects } from "./connectorAcceptance";
import type { StartupPreferences } from "./workspaceRoute";
import { applyWslScanPreference, isWslScanPreferenceApplyError, runWslGatedDiscovery, type WslGatedDiscoveryScope } from "./wslScanGate";
import { displayAppText, projectAppMetas, sessionAppMeta, type AppMeta } from "./app-meta";
import { InspectorPane, ProjectWorkspace, Sidebar, ToolWorkspace, WorkspaceGrid } from "./WorkspaceShell";
import { PanelBoundary, TOUR_PANEL_CLOSE_HELP } from "./ErrorBoundary";
import { selectedProjectActivation, useProjectWorkspace } from "./useProjectWorkspace";
import { createProjectListOrder } from "./projectListOrder";
import { loadStartupSideData } from "./startupSideData";
import { useTabDrag } from "./hooks/useTabDrag";
import type { BeginnerHelpConcept } from "./BeginnerHelp";
import { FileActionsHelpContext, recoveryNavigationHelp } from "./fileActionsHelp";
// The help catalogue loads with the first "?" so its text stays out of the start-up bundle.
const ConceptHelp = lazy(() => import("./BeginnerHelp").then((module) => ({ default: module.ConceptHelp })));
import { Term } from "./Term";
import { CountUp, SuccessPulse, compactLocalPath, displayLocalPath, formatBytes, formatOptionalBytes, formatTimestamp, orphanReferenceStatusText, storedBooleanPreference } from "./ui";
import { withAutomationPanelError, type AutomationPanel, type AutomationPanelErrors } from "./automationPanelErrors";
import type { AiExplainTarget } from "./views/AiAssist";
import { DeferredProjectCenterView as ProjectCenterView } from "./views/DeferredProjectCenterView";
import { addTreeMoveMarks, EMPTY_TREE_MOVE_MARKS, movePathKey, TreeMoveMarksContext, type TreeMoveMarks } from "./views/project-center/treeMoveMarks";
import { projectSidebarSummaryLabel } from "./projectSidebarSummary";
const ChangeAccessDialog = lazy(() => import("./views/project-center/ChangeAccessDialog").then((module) => ({ default: module.ChangeAccessDialog })));
import type { RewriteTarget } from "./views/RewriteDialog";
import type { ApplyOnTopResult, ChangeUnlockNext } from "./views/project-center/types";
import { guidedTourStepCopy, guidedTourStorageKey, replayExampleVisibility, TOUR_SELECTORS, type GuidedTourMode, type TourFinishChoice, type TourStep } from "./views/GuidedTour";
// The tour spotlight loads only when a tour starts.
const GuidedTour = lazy(() => import("./views/GuidedTourSpotlight").then((module) => ({ default: module.GuidedTour })));
import type { LearningDestination, LearningTutorialId } from "./views/LearningCenter";
import type { DiscoveryConversationList, DiscoveryFolderSearch, DuplicateConfirmStateMap } from "./views/DiscoverView";
import type { BuildProject, DeepScanProgress, DeepScanStage } from "./views/DeepScanProgressOverlay";
import type { RecoveryRestoreAllGroup, RecoveryRestoreAllItem, RecoveryRestoreAllOutcome, RecoveryRestoreAllProgress, RecoveryRestoreAllResult } from "./views/RecoveryView";
import { RecoveryRequiredDialog } from "./views/RecoveryRequiredDialog";
import { handledFinalRemoveEntryIds as computeHandledFinalRemoveEntryIds } from "./finalRemoveHandled";
import type {
  AdapterSummary,
  AiAppActionRunning,
  AiAppShow,
  AiRewriteProposal,
  AiSuggestionApplyResult,
  AutomationActivityEntry,
  AutomationAgentSummary,
  AutomationCliPairing,
  AutomationCredential,
  AutomationStatus,
  DashboardSummary,
  DocumentHit,
  DuplicateCandidates,
  FilePreview,
  FinalRemoveBatchPreview,
  FinalRemoveBatchProgress,
  FinalRemoveBatchResult,
  FinalRemoveBatchStatus,
  FinalRemoveObjectDecision,
  FinalRemoveScope,
  FolderExplanation,
  FolderInvestigation,
  GraphMap,
  GraphMapExpansionState,
  LostProjectCandidates,
  MutationActivityLog,
  MutationLockInspection,
  MutationProgress,
  MutationMoveSummary,
  MutationRestorableEntries,
  NavItem,
  NodeRelationships,
  OperationPlan,
  OrphanCandidates,
  OrphanStatus,
  OpenTargetInspection,
  OpenTargetPreparation,
  PinnedItem,
  PlanPreviewStatus,
  PreviewPolicy,
  PreviewMode,
  AppRemovalRecord,
  PersistedAppRemoval,
  ProjectDiscoveryCandidate,
  InstalledApp,
  ProjectDiscoveryReport,
  ProjectFootprintSummary,
  ProjectRemovalSummary,
  ProjectLocation,
  ProjectSummary,
  ProjectScanState,
  QuickOpenResult,
  RecentItem,
  RecoveryPending,
  RiskReport,
  ScanRoot,
  ScanStatus,
  SessionDiscoveryCandidate,
  SessionPreview,
  SecurityStatus,
  ShellIntegrationStatus,
  ShellOpenMode,
  ProcessResourceUsage,
  ProtectedZone,
  SystemResourceProfile,
  WatcherStatus,
  RecoveryResolveDecision,
  DeleteLinkHoldPlace,
  ReviewDeleteMode,
  CliShortcutState,
  DeepSearchStatus
} from "./types";

const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";
const aiAssistanceDescription = connectorFrontendBuild ? "Choose who explains code, who gives a second opinion and which apps can access your projects." : "";
// The base edition is just "Code Hangar": only the
// AI Connector carries an edition name, so the badge shows only there.
const frontendEditionLabel = connectorFrontendBuild ? "AI Connector" : null;
// The Local edition has no AI of its own, so its words never mention AI settings or sending to AI.
const SETTINGS_NAV_HELP = connectorFrontendBuild ? "Appearance, help, project folders, protected files, AI and system." : LOCAL_SETTINGS_HELP;
const PROTECTED_FILES_SUMMARY = `See which files keep their contents hidden: no preview, no search${connectorFrontendBuild ? ", never sent to AI" : ""}.`;
const tutorialStorageKey = guidedTourStorageKey(connectorFrontendBuild ? "connector" : "local");
const learningProgressStorageKey = `codehangar:learning-progress-v1:${connectorFrontendBuild ? "connector" : "local"}`;
const connectorApiLoader = connectorFrontendBuild
  ? () => import("./connectorApi").then((module) => module.connectorApi)
  : null;
const EmptyConnectorView = () => null;

async function requireConnectorApi() {
  if (!connectorApiLoader) {
    throw new Error("This version of Code Hangar doesn't include this feature.");
  }
  return connectorApiLoader();
}

const DecisionProviderSettings = connectorFrontendBuild ? lazy(() => import("./views/DecisionProviderSettings").then((module) => ({ default: module.DecisionProviderSettings }))) : null;
const SettingsAppearanceView = lazy(() => import("./views/SettingsView").then((module) => ({ default: module.SettingsAppearanceView })));
const OverviewView = lazy(() => import("./views/OverviewView").then((module) => ({ default: module.OverviewView })));
const FolderInvestigationBanner = lazy(() => import("./views/FolderInvestigationBanner"));
const SettingsAutomationView = connectorFrontendBuild
  ? lazy(() => import("./views/SettingsView").then((module) => ({ default: module.SettingsAutomationView })))
  : EmptyConnectorView;
const SettingsConnectedAppsView = connectorFrontendBuild
  ? lazy(() => import("./views/SettingsView").then((module) => ({ default: module.SettingsConnectedAppsView })))
  : EmptyConnectorView;
const SettingsCliPairingView = connectorFrontendBuild
  ? lazy(() => import("./views/SettingsView").then((module) => ({ default: module.SettingsCliPairingView })))
  : EmptyConnectorView;
const SettingsFoldersView = lazy(() => import("./views/SettingsView").then((module) => ({ default: module.SettingsFoldersView })));
const SettingsProtectionView = lazy(() => import("./views/SettingsView").then((module) => ({ default: module.SettingsProtectionView })));
// Settings › System (with its support file and word list) loads only when that page opens.
const SettingsSystemView = lazy(() => import("./views/SettingsSystemView").then((module) => ({ default: module.SettingsSystemView })));
const SettingsGlossaryCard = lazy(() => import("./views/SettingsView").then((module) => ({ default: module.SettingsGlossaryCard })));
const LearningCenter = connectorFrontendBuild
  ? lazy(() => import("./views/ConnectorLearningCenter").then((module) => ({ default: module.LearningCenter })))
  : lazy(() => import("./views/LearningCenter").then((module) => ({ default: module.LearningCenter })));
const LearningWizardDialog = connectorFrontendBuild
  ? lazy(() => import("./views/ConnectorLearningCenter").then((module) => ({ default: module.LearningWizardDialog })))
  : lazy(() => import("./views/LearningCenter").then((module) => ({ default: module.LearningWizardDialog })));
const UnsavedDraftsDialog = lazy(() => import("./views/UnsavedDraftsDialog").then((module) => ({ default: module.UnsavedDraftsDialog })));
const ShellOpenModeDialog = lazy(() => import("./views/ShellOpenModeDialog"));
const StandaloneDocumentView = lazy(() => import("./views/StandaloneDocumentView"));
const RecoveryView = lazy(() => import("./views/RecoveryView").then((module) => ({ default: module.RecoveryView })));
const FinalRemoveReviewDialog = lazy(() => import("./views/FinalRemoveReviewDialog").then((module) => ({ default: module.FinalRemoveReviewDialog })));
// Review & clean › Delete and its start-up check load only when shown.
const DeleteFilesHost = lazy(() => import("./views/DeleteFilesHost"));
// Second opinion in Delete, Move, Recovery's Delete permanently and Remove… (AI Connector
// only). The Local edition never loads it, so every slot there stays empty.
const SecondOpinionSlot = connectorFrontendBuild ? lazy(() => import("./views/SecondOpinionSlot")) : null;
function secondOpinionFor(context: DecisionContext | null): ReactNode {
  return SecondOpinionSlot ? <Suspense fallback={null}><SecondOpinionSlot context={context} /></Suspense> : undefined;
}
// Delete, when a link keeps every file: optional second-opinion advice and the separate local
// human choice to check the list past it (AI Connector only; the backend validates that choice).
const LinkHoldSecondOpinion = connectorFrontendBuild ? lazy(() => import("./views/LinkHoldSecondOpinion")) : null;
function deleteSecondOpinionFor(planJobId: string, mode: ReviewDeleteMode, links: DeleteLinkHoldPlace): ReactNode {
  const hold = links.linkHold;
  if (LinkHoldSecondOpinion && hold && !hold.passed) {
    // The folders kept as one item the person ticked are part of the exact advisory context.
    const unlisted = links.unlisted;
    const context = unlisted ? { kind: "reviewDeleteLinks" as const, planJobId, mode, unlisted } : { kind: "reviewDeleteLinks" as const, planJobId, mode };
    const listed = unlisted ? `:${unlisted.rebuildable ? "r" : ""}${unlisted.caches ? "c" : ""}${unlisted.git ? "g" : ""}` : "";
    return <Suspense fallback={null}><LinkHoldSecondOpinion key={`${planJobId}:${mode}${listed}`} context={context} linkHold={hold} deletePastLink={links.deletePastLink} linksKept={links.linksKept} /></Suspense>;
  }
  return secondOpinionFor({ kind: "reviewDelete", planJobId, mode, unlisted: links.unlisted });
}
const InterruptedDeleteDialog = lazy(() => import("./views/InterruptedDeleteDialog"));
// The Find all my projects panel loads only when a search starts.
const DeepScanProgressOverlay = lazy(() => import("./views/DeepScanProgressOverlay"));
const InspectorView = lazy(() => import("./views/InspectorView").then((module) => ({ default: module.InspectorView })));
const DiscoverSearchView = lazy(() => import("./views/DiscoverView").then((module) => ({ default: module.DiscoverSearchView })));
const DiscoverOrphansView = lazy(() => import("./views/DiscoverView").then((module) => ({ default: module.DiscoverOrphansView })));
const DiscoverDuplicatesView = lazy(() => import("./views/DiscoverView").then((module) => ({ default: module.DiscoverDuplicatesView })));
const DiscoverProjectDiscoveryView = lazy(() => import("./views/DiscoverView").then((module) => ({ default: module.DiscoverProjectDiscoveryView })));
const OrganizeView = lazy(() => import("./views/OrganizeView").then((module) => ({ default: module.OrganizeView })));
const AiExplainPanel = connectorFrontendBuild
  ? lazy(() => import("./views/AiAssist").then((module) => ({ default: module.AiExplainPanel })))
  : EmptyConnectorView;
const AiAssistKeyCard = connectorFrontendBuild
  ? lazy(() => import("./views/AiAssist").then((module) => ({ default: module.AiAssistKeyCard })))
  : EmptyConnectorView;
const ReviewImpactView = lazy(() => import("./views/ReviewImpactView").then((module) => ({ default: module.ReviewImpactView })));
const RewriteDialog = connectorFrontendBuild
  ? lazy(() => import("./views/RewriteDialog").then((module) => ({ default: module.RewriteDialog })))
  : EmptyConnectorView;
const RecapAiLayer = connectorFrontendBuild
  ? lazy(() => import("./views/RecapAiLayer").then((module) => ({ default: module.RecapAiLayer })))
  : undefined;
const ConnectorGuidedTour = connectorFrontendBuild
  ? lazy(() => import("./views/ConnectorGuidedTour").then((module) => ({ default: module.ConnectorGuidedTour })))
  : EmptyConnectorView;

function ToolViewFallback() {
  return (
    <section className="pane-section compact">
      <p className="muted result-empty">Loading…</p>
    </section>
  );
}

function storedLearningProgress(): LearningTutorialId[] {
  try {
    const value = JSON.parse(window.localStorage.getItem(learningProgressStorageKey) ?? "[]");
    return Array.isArray(value) ? value.filter((item): item is LearningTutorialId => typeof item === "string") : [];
  } catch {
    return [];
  }
}

interface OpenTab {
  nodeId: number;
  projectId: number;
  label: string;
  path: string;
}

/** Reader destinations live only in the window's Back/Forward stacks. */
interface WorkspaceHistoryRoute extends WorkspaceRoute {
  fileNodeId?: number;
  conversation?: SessionDiscoveryCandidate;
  conversationList?: DiscoveryConversationList;
}

interface OpenNodeOptions {
  replaceHistory?: boolean;
  /** A pending Back/Forward request must not overtake a newer navigation intent. */
  historyRequest?: number;
  allowProjectSwitch?: boolean;
  mode?: PreviewMode;
  recordRecent?: boolean;
  /** Known owner from a cross-project result. The backend validates this node/project pair. */
  projectId?: number | null;
  /** Refresh the preview content only (e.g. the watcher noticed a disk change):
   *  never switch primary/project/right-pane views or touch route history, so a
   *  background refresh can't yank the user out of the screen they are on. */
  refreshOnly?: boolean;
}

interface StartupProgress {
  active: boolean;
  label: string;
  detail: string;
  progress: number;
}

interface DuplicateSearchOverrides {
  scope?: "file" | "current" | "all";
  minPreset?: string;
  customMiB?: number;
  fileKind?: string;
  limit?: number;
  currentFileNodeId?: number | null;
}

type AppearanceFontSize = "compact" | "comfortable" | "large" | "xlarge";
type AppearanceDensity = "compact" | "comfortable" | "spacious";
type AppearanceContrast = "standard" | "high";
type ThemeMode = "light" | "oled";
type SessionInventoryState = "restoring" | "fresh" | "partial" | "cached" | "unavailable";

const PANE_WIDTH_STORAGE_KEY = "codehangar:pane-widths";
const TREE_WIDTH_STORAGE_KEY = "codehangar:tree-pane-width";
const SIDEBAR_COLLAPSE_STORAGE_KEY = "codehangar:sidebar-collapse-v2";
const PERFORMANCE_MODE_STORAGE_KEY = "codehangar:performance-mode";
const SHOW_DEMO_PROJECTS_STORAGE_KEY = "codehangar:show-demo-projects";
const THEME_MODE_STORAGE_KEY = "codehangar:theme-mode";
const ADVANCED_MODE_STORAGE_KEY = "codehangar:advanced-mode";
const SHOW_PROJECT_PATHS_STORAGE_KEY = "codehangar:show-project-paths-v2";
const SEARCH_INCLUDE_CODE_STORAGE_KEY = "codehangar:search-include-code-v1";
/** How often, and for how long, the permanent-delete check retries while the project list opens. */
const FINAL_REMOVE_RECHECK_MS = 3000;
const FINAL_REMOVE_MAX_RECHECKS = 100;

const SHOW_TOPBAR_NAV_STORAGE_KEY = "codehangar:show-topbar-nav-v4";
const PROJECT_SORT_STORAGE_KEY = "codehangar:project-sort";
const PROJECT_APP_FILTER_STORAGE_KEY = "codehangar:project-app-filter";
const PROJECT_STATUS_FILTER_STORAGE_KEY = "codehangar:project-status-filter";
const SESSION_SORT_STORAGE_KEY = "codehangar:session-sort";
const SESSION_APP_FILTER_STORAGE_KEY = "codehangar:session-app-filter";
const DISCOVERY_INCLUDE_LOOSE_STORAGE_KEY = "codehangar:discovery-include-loose";
const DISCOVERY_INCLUDE_AGENTS_STORAGE_KEY = "codehangar:discovery-include-agents";
const INVENTORY_INCLUDE_STORAGE_KEY = "codehangar:inventory-include";
const ARCHIVED_COLLAPSE_STORAGE_KEY = "codehangar:projects-archived-collapsed";
const PANE_COLLAPSE_STORAGE_KEY = "codehangar:pane-collapse";
const APPEARANCE_STORAGE_KEY = "codehangar:appearance";
const STARTUP_PREFERENCES_STORAGE_KEY = "codehangar:startup-preferences-v1";
const LAST_WORKSPACE_ROUTE_STORAGE_KEY = "codehangar:last-workspace-route-v1";
const DEPRECATED_PROJECT_CACHE_STORAGE_KEY = "codehangar:project-cache-v1";
const PROJECT_LIST_PREVIEW_LIMIT = 8;
const SESSION_GROUP_PREVIEW_LIMIT = 3;
const DEFAULT_LEFT_PANE_WIDTH = 286;
const DEFAULT_TREE_PANE_WIDTH = 388;
const DEFAULT_RIGHT_PANE_WIDTH = 318;
const COLLAPSED_PANE_WIDTH = 44;
const MIB = 1024 * 1024;
const GIB = 1024 * MIB;

function yieldToUi() {
  return new Promise<void>((resolve) => {
    window.setTimeout(resolve, 0);
  });
}

function delay(ms: number) {
  return new Promise<void>((resolve) => {
    window.setTimeout(resolve, ms);
  });
}

function afterFirstPaint() {
  return new Promise<void>((resolve) => {
    let settled = false;
    const done = () => {
      if (settled) return;
      settled = true;
      resolve();
    };
    window.requestAnimationFrame(() => window.requestAnimationFrame(done));
    // WebView2 (Windows) pauses requestAnimationFrame whenever the window is occluded, minimized
    // or in the background. Without a fallback, a project clicked while the window is not in the
    // foreground would gate its load behind a paint that never happens — the spinner then hangs
    // forever with no backend call. Resolve after a short delay regardless so the load always runs.
    window.setTimeout(done, 250);
  });
}

const FINAL_REMOVE_PHASES: readonly FinalRemoveBatchProgress["phase"][] = [
  "waitingForUac",
  "verifyingArchives",
  "roundtrip",
  "parentDisposition",
  "deleting",
  "cleaningDirs",
  "stoppingAfterCurrentTopologyGroup",
  "finished",
  "interrupted"
];

const FINAL_REMOVE_RESULT_STATUSES: readonly FinalRemoveBatchResult["status"][] = [
  "completed",
  "partial",
  "cancelled",
  "failed",
  "interrupted"
];

const FINAL_REMOVE_ITEM_STATES = new Set([
  "planned",
  "archiveFinalizing",
  "archiveVerified",
  "blocked",
  "deleteIntent",
  "deleted",
  "deleteFailed",
  "kept",
  "reconciledDeleted"
]);

const FINAL_REMOVE_REASON_CODES = new Set([
  "archiveVerified",
  "legacyContentOnly",
  "archiveMissing",
  "archiveCorrupt",
  "unsupportedReparse",
  "unsupportedEfs",
  "unsupportedObjectStream",
  "externalHardlink",
  "nonNtfs",
  "cloudOrRecall",
  "locked",
  "identityChanged",
  "insufficientSpace",
  "permissionDenied",
  "helperUnsigned",
  "helperUntrusted",
  "releaseManifestMismatch",
  "uacCancelled",
  "capacityBlocked",
  "scratchCleanupPending",
  "stopRequested",
  "archiveFailed",
  "helperFailed",
  "notReached",
  "answeredNotFinished",
  "descendantKept",
  "interrupted"
]);

function isSafeNonnegativeInteger(value: unknown): value is number {
  return Number.isSafeInteger(value) && (value as number) >= 0;
}

function isFinalRemovePhase(value: unknown): value is FinalRemoveBatchProgress["phase"] {
  return FINAL_REMOVE_PHASES.includes(value as FinalRemoveBatchProgress["phase"]);
}

function isExplicitlyEligibleFinalRemoveObject(object: FinalRemoveObjectDecision): boolean {
  return object.eligibility === "ready" || object.eligibility === "needsArchiveV2";
}

function assertFinalRemovePreviewContract(preview: FinalRemoveBatchPreview): void {
  if (preview.archivesRetained !== true) {
    throw new Error("Couldn't check what can be deleted permanently: Code Hangar couldn't confirm that safety archives are kept. Nothing was selected for deletion.");
  }
  if (!preview.previewId
    || !/^v2:[0-9a-f]{64}$/u.test(preview.previewDigest)
    || !Number.isFinite(Date.parse(preview.expiresAt))
    || !Number.isSafeInteger(preview.maxDeleteObjects)
    || preview.maxDeleteObjects < 0) {
    throw new Error("Couldn't check what can be deleted permanently: the answer was missing its reference, time limit or item limit. Nothing was selected for deletion.");
  }
  if (!Array.isArray(preview.projects)
    || !Array.isArray(preview.objects)
    || !Array.isArray(preview.volumes)
    || !Array.isArray(preview.eligibleTopologyGroupIds)) {
    throw new Error("Couldn't check what can be deleted permanently: the list of projects, items or drives was damaged. Nothing was selected for deletion.");
  }
  const projectIds = preview.projects.map((project) => project?.groupId);
  const volumeIds = preview.volumes.map((volume) => volume?.volumeId);
  const entryIds = preview.objects.map((object) => object?.entryId);
  const projectIdSet = new Set(projectIds);
  const volumeIdSet = new Set(volumeIds);
  const projectsValid = preview.projects.every((project) => (
    project
    && typeof project.groupId === "string"
    && project.groupId.length > 0
    && typeof project.projectName === "string"
    && typeof project.originalRoot === "string"
    && isSafeNonnegativeInteger(project.totalObjects)
    && isSafeNonnegativeInteger(project.ready)
    && isSafeNonnegativeInteger(project.needsArchiveV2)
    && isSafeNonnegativeInteger(project.blocked)
    && project.ready + project.needsArchiveV2 + project.blocked === project.totalObjects
    && Array.isArray(project.blockedSubtrees)
    && project.blockedSubtrees.every((subtree) => (
      subtree
      && typeof subtree.root === "string"
      && isSafeNonnegativeInteger(subtree.count)
      && Array.isArray(subtree.reasonCodes)
      && subtree.reasonCodes.every((reasonCode) => FINAL_REMOVE_REASON_CODES.has(reasonCode))
    ))
  ));
  const volumesValid = preview.volumes.every((volume) => (
    volume
    && typeof volume.volumeId === "string"
    && volume.volumeId.length > 0
    && typeof volume.label === "string"
    && isSafeNonnegativeInteger(volume.alreadyFreedFromSourceBytes)
    && isSafeNonnegativeInteger(volume.heldAllocatedBytes)
    && isSafeNonnegativeInteger(volume.projectedReleaseBytes)
    && isSafeNonnegativeInteger(volume.archiveRetainedAllocatedBytes)
    && (volume.freeBytesBefore == null || isSafeNonnegativeInteger(volume.freeBytesBefore))
    && (volume.freeBytesAfter == null || isSafeNonnegativeInteger(volume.freeBytesAfter))
    && (volume.observedDeltaBytes == null || Number.isSafeInteger(volume.observedDeltaBytes))
    && ["exactObjectAllocation", "estimated", "observedNoisy"].includes(volume.quality)
  ));
  const objectsValid = preview.objects.every((object) => (
      !object
        ? false
        : isSafeNonnegativeInteger(object.entryId)
          && typeof object.groupId === "string"
          && projectIdSet.has(object.groupId)
          && typeof object.topologyGroupId === "string"
          && object.topologyGroupId.length > 0
          && typeof object.relativePath === "string"
          && ["file", "directory"].includes(object.kind)
          && ["held", "deleting", "deleted", "restored"].includes(object.lifecycle)
          && ["ready", "needsArchiveV2", "blocked"].includes(object.eligibility)
          && FINAL_REMOVE_REASON_CODES.has(object.reasonCode)
          && typeof object.reason === "string"
          && (object.remediation == null || typeof object.remediation === "string")
          && (object.archiveId == null || typeof object.archiveId === "string")
          && ["none", "contentOnlyLegacy", "pending", "objectCompleteVerified", "invalid"].includes(object.objectArchiveState)
          && typeof object.heldVolumeId === "string"
          && volumeIdSet.has(object.heldVolumeId)
          && typeof object.heldVolumeLabel === "string"
          && isSafeNonnegativeInteger(object.logicalBytes)
          && (object.allocatedBytes == null || isSafeNonnegativeInteger(object.allocatedBytes))
          && ["exactStreams", "logicalUpperBound", "unknown"].includes(object.measurement)
  ));
  if (!projectsValid
    || !volumesValid
    || !objectsValid
    || typeof preview.requiresElevation !== "boolean"
    || preview.requiresElevation !== preview.objects.some((object) => (
      object.lifecycle === "held" && object.eligibility === "needsArchiveV2"
    ))
    || !isSafeNonnegativeInteger(preview.blockedObjects)
    || preview.blockedObjects !== preview.objects.filter((object) => object.eligibility === "blocked").length
    || projectIdSet.size !== projectIds.length
    || volumeIdSet.size !== volumeIds.length
    || new Set(entryIds).size !== entryIds.length
    || preview.eligibleTopologyGroupIds.some((id) => typeof id !== "string" || id.length === 0)
    || new Set(preview.eligibleTopologyGroupIds).size !== preview.eligibleTopologyGroupIds.length) {
    throw new Error("Couldn't check what can be deleted permanently: some items had an unknown state or an unclear group. Items like that always stay, and nothing was selected for deletion.");
  }
}

function heldFinalRemoveMembersByTopology(objects: readonly FinalRemoveObjectDecision[]) {
  const membersByTopology = new Map<string, FinalRemoveObjectDecision[]>();
  for (const object of objects) {
    if (object.lifecycle !== "held") continue;
    const members = membersByTopology.get(object.topologyGroupId) ?? [];
    members.push(object);
    membersByTopology.set(object.topologyGroupId, members);
  }
  return membersByTopology;
}

function assertFinalRemoveBatchStatus(status: FinalRemoveBatchStatus, expectedBatchId: string): void {
  const progress = status.progress;
  if (!progress || !expectedBatchId || progress.batchId !== expectedBatchId) {
    throw new Error("The progress update belonged to a different permanent delete.");
  }
  if (!isFinalRemovePhase(progress.phase)) {
    throw new Error("The permanent delete reported an unknown step, so Code Hangar can't tell what was deleted.");
  }
  if (!Number.isSafeInteger(progress.total)
    || !Number.isSafeInteger(progress.completed)
    || progress.total < 0
    || progress.completed < 0
    || progress.completed > progress.total
    || (progress.currentPath != null && typeof progress.currentPath !== "string")) {
    throw new Error("The permanent delete reported progress numbers that don't add up.");
  }
  if (progress.phase === "finished" && !status.result) {
    throw new Error("The permanent delete said it finished but sent no result.");
  }
  if (progress.phase === "interrupted" && !status.result) {
    throw new Error("The permanent delete was interrupted and sent no result, so Code Hangar must check its past actions first.");
  }
  if (!status.result) return;
  const result = status.result;
  if (progress.phase !== "finished" && progress.phase !== "interrupted") {
    throw new Error("The permanent delete sent a final result while it was still running, so Code Hangar must check its past actions first.");
  }
  const counts = [result.requestedObjects, result.deletedObjects, result.keptObjects, result.failedObjects];
  const projectIds = Array.isArray(result.projects)
    ? result.projects.map((project) => project?.groupId)
    : [];
  const resultVolumeIds = Array.isArray(result.volumes)
    ? result.volumes.map((volume) => volume?.volumeId)
    : [];
  const resultEntryIds = Array.isArray(result.items)
    ? result.items.map((item) => item?.entryId)
    : [];
  const projectRowsValid = Array.isArray(result.projects) && result.projects.every((project) => (
    project
    && typeof project.groupId === "string"
    && project.groupId.length > 0
    && isSafeNonnegativeInteger(project.deleted)
    && isSafeNonnegativeInteger(project.kept)
    && isSafeNonnegativeInteger(project.failed)
  ));
  const projectTotalsMatch = !projectRowsValid || result.projects.length === 0 || (
    result.projects.reduce((total, project) => total + project.deleted, 0) === result.deletedObjects
    && result.projects.reduce((total, project) => total + project.kept, 0) === result.keptObjects
    && result.projects.reduce((total, project) => total + project.failed, 0) === result.failedObjects
  );
  const volumeRowsValid = Array.isArray(result.volumes) && result.volumes.every((volume) => (
    volume
    && typeof volume.volumeId === "string"
    && volume.volumeId.length > 0
    && typeof volume.label === "string"
    && isSafeNonnegativeInteger(volume.alreadyFreedFromSourceBytes)
    && isSafeNonnegativeInteger(volume.heldAllocatedBytes)
    && isSafeNonnegativeInteger(volume.projectedReleaseBytes)
    && isSafeNonnegativeInteger(volume.archiveRetainedAllocatedBytes)
    && (volume.freeBytesBefore == null || isSafeNonnegativeInteger(volume.freeBytesBefore))
    && (volume.freeBytesAfter == null || isSafeNonnegativeInteger(volume.freeBytesAfter))
    && (volume.observedDeltaBytes == null || Number.isSafeInteger(volume.observedDeltaBytes))
    && ["exactObjectAllocation", "estimated", "observedNoisy"].includes(volume.quality)
  ));
  if (result.batchId !== expectedBatchId
    || result.archiveRetained !== true
    || !FINAL_REMOVE_RESULT_STATUSES.includes(result.status)
    || !Array.isArray(result.projects)
    || !Array.isArray(result.volumes)
    || !Array.isArray(result.items)
    || !projectRowsValid
    || new Set(projectIds).size !== projectIds.length
    || new Set(resultVolumeIds).size !== resultVolumeIds.length
    || new Set(resultEntryIds).size !== resultEntryIds.length
    || !projectTotalsMatch
    || !volumeRowsValid
    || result.items.some((item) => (
      !item
      || !isSafeNonnegativeInteger(item.entryId)
      || !FINAL_REMOVE_ITEM_STATES.has(item.state)
      || (item.reasonCode != null && !FINAL_REMOVE_REASON_CODES.has(item.reasonCode))
      || (item.error != null && typeof item.error !== "string")
    ))
    || counts.some((count) => !Number.isSafeInteger(count) || count < 0)
    || result.deletedObjects + result.keptObjects + result.failedObjects !== result.requestedObjects
    || progress.total !== result.requestedObjects) {
    throw new Error("The permanent delete's result doesn't add up: its reference, safety-archive proof or counts don't match.");
  }
}

function waitForResidentUiActivation(signal: AbortSignal) {
  return new Promise<void>((resolve) => {
    let settled = false;
    let unlisten: (() => void) | undefined;

    const cleanup = () => {
      window.removeEventListener("focus", handleWindowActivation);
      document.removeEventListener("visibilitychange", handleWindowActivation);
      signal.removeEventListener("abort", finish);
      unlisten?.();
    };
    const finish = () => {
      if (settled) return;
      settled = true;
      cleanup();
      resolve();
    };
    const handleWindowActivation = () => {
      void api.residentWindowVisible()
        .then((visible) => {
          if (visible) finish();
        })
        .catch(() => undefined);
    };

    window.addEventListener("focus", handleWindowActivation);
    document.addEventListener("visibilitychange", handleWindowActivation);
    signal.addEventListener("abort", finish, { once: true });
    void listen("resident-window-shown", () => finish())
      .then((release) => {
        if (settled) release();
        else unlisten = release;
      })
      .catch(() => undefined);

    // Close the small race between the startup commands and listener registration.
    // WebView2 may report DOM visibility/focus while its native Tauri window is
    // hidden, so only the backend's actual window state can release this gate.
    if (signal.aborted) finish();
    else handleWindowActivation();
  });
}

function initialPaneWidths() {
  if (typeof window === "undefined") {
    return { left: DEFAULT_LEFT_PANE_WIDTH, right: DEFAULT_RIGHT_PANE_WIDTH };
  }
  try {
    const stored = window.localStorage.getItem(PANE_WIDTH_STORAGE_KEY);
    if (!stored) return { left: DEFAULT_LEFT_PANE_WIDTH, right: DEFAULT_RIGHT_PANE_WIDTH };
    const parsed = JSON.parse(stored) as { left?: number; right?: number };
    return {
      left: clamp(parsed.left ?? DEFAULT_LEFT_PANE_WIDTH, 176, 460),
      right: clamp(parsed.right ?? DEFAULT_RIGHT_PANE_WIDTH, 190, 560)
    };
  } catch {
    return { left: DEFAULT_LEFT_PANE_WIDTH, right: DEFAULT_RIGHT_PANE_WIDTH };
  }
}

function initialPaneCollapse() {
  if (typeof window === "undefined") return startupPaneCollapse();
  try {
    const stored = window.localStorage.getItem(PANE_COLLAPSE_STORAGE_KEY);
    const preferences = initialStartupPreferences();
    if (!stored) return startupPaneCollapse(undefined, preferences);
    const parsed = JSON.parse(stored) as { left?: boolean; right?: boolean };
    return startupPaneCollapse(parsed, preferences);
  } catch {
    return startupPaneCollapse(undefined, initialStartupPreferences());
  }
}

function initialStartupPreferences(): StartupPreferences {
  if (typeof window === "undefined") return normalizeStartupPreferences(null);
  try {
    return normalizeStartupPreferences(JSON.parse(window.localStorage.getItem(STARTUP_PREFERENCES_STORAGE_KEY) ?? "null"));
  } catch {
    return normalizeStartupPreferences(null);
  }
}

function initialStoredWorkspaceRoute(): WorkspaceRoute | null {
  if (typeof window === "undefined") return null;
  try {
    return parseWorkspaceRoute(JSON.parse(window.localStorage.getItem(LAST_WORKSPACE_ROUTE_STORAGE_KEY) ?? "null"));
  } catch {
    return null;
  }
}

function initialAppearance(): {
  fontSize: AppearanceFontSize;
  density: AppearanceDensity;
  contrast: AppearanceContrast;
  reduceMotion: boolean;
} {
  const fallback: {
    fontSize: AppearanceFontSize;
    density: AppearanceDensity;
    contrast: AppearanceContrast;
    reduceMotion: boolean;
  } = {
    fontSize: "comfortable" as AppearanceFontSize,
    density: "comfortable" as AppearanceDensity,
    contrast: "standard" as AppearanceContrast,
    reduceMotion: false
  };
  if (typeof window === "undefined") return fallback;
  try {
    const parsed = JSON.parse(window.localStorage.getItem(APPEARANCE_STORAGE_KEY) ?? "{}") as Partial<typeof fallback>;
    return {
      fontSize: isAppearanceFontSize(parsed.fontSize) ? parsed.fontSize : fallback.fontSize,
      density: isAppearanceDensity(parsed.density) ? parsed.density : fallback.density,
      contrast: parsed.contrast === "high" ? "high" : fallback.contrast,
      reduceMotion: Boolean(parsed.reduceMotion)
    };
  } catch {
    return fallback;
  }
}

function isAppearanceFontSize(value: unknown): value is AppearanceFontSize {
  return value === "compact" || value === "comfortable" || value === "large" || value === "xlarge";
}

function isAppearanceDensity(value: unknown): value is AppearanceDensity {
  return value === "compact" || value === "comfortable" || value === "spacious";
}

function initialTreePaneWidth() {
  if (typeof window === "undefined") {
    return DEFAULT_TREE_PANE_WIDTH;
  }
  // No stored value must yield the default: Number(null) is 0, which would clamp
  // to the 300px minimum and silently kill the wider default.
  const raw = window.localStorage.getItem(TREE_WIDTH_STORAGE_KEY);
  if (!raw) return DEFAULT_TREE_PANE_WIDTH;
  const stored = Number(raw);
  return Number.isFinite(stored) ? clamp(stored, 300, 720) : DEFAULT_TREE_PANE_WIDTH;
}

function initialSidebarCollapse() {
  // Only Projects is expanded by default; everything else starts collapsed so the
  // sidebar opens tidy. Once the user toggles a section the choice is persisted.
  const defaults = { projects: false, sessions: true, pinned: true, recent: true };
  if (typeof window === "undefined") {
    return defaults;
  }
  try {
    const stored = window.localStorage.getItem(SIDEBAR_COLLAPSE_STORAGE_KEY);
    if (!stored) return defaults;
    const parsed = JSON.parse(stored) as { projects?: boolean; sessions?: boolean; pinned?: boolean; recent?: boolean };
    return { projects: Boolean(parsed.projects), sessions: Boolean(parsed.sessions), pinned: Boolean(parsed.pinned), recent: Boolean(parsed.recent) };
  } catch {
    return defaults;
  }
}

function initialDemoProjectPreference() {
  if (typeof window === "undefined") return null;
  const stored = window.localStorage.getItem(SHOW_DEMO_PROJECTS_STORAGE_KEY);
  if (stored === "true") return true;
  if (stored === "false") return false;
  return null;
}

function initialPerformanceMode(): PerformanceMode {
  if (typeof window === "undefined") return "priority";
  const stored = window.localStorage.getItem(PERFORMANCE_MODE_STORAGE_KEY);
  if (stored === "boost" || stored === "priority") return "priority";
  if (stored === "max") return "max";
  if (stored === "balanced") return "balanced";
  return "priority";
}

function initialThemeMode(): ThemeMode {
  if (typeof window === "undefined") return "light";
  return window.localStorage.getItem(THEME_MODE_STORAGE_KEY) === "oled" ? "oled" : "light";
}

function initialAdvancedMode(): boolean {
  if (typeof window === "undefined") return false;
  return window.localStorage.getItem(ADVANCED_MODE_STORAGE_KEY) === "true";
}

function initialShowAllProjectPaths(): boolean {
  if (typeof window === "undefined") return false;
  // Project names are the primary scan target. Keep full paths available as an
  // explicit preference without spending two lines per project on first run.
  return storedBooleanPreference(window.localStorage.getItem(SHOW_PROJECT_PATHS_STORAGE_KEY), false);
}

function initialSearchIncludeCode(): boolean {
  if (typeof window === "undefined") return false;
  // Off by default: Search inside files searches project docs, and Include code
  // reads code files live, which takes longer across many projects.
  try {
    return storedBooleanPreference(window.localStorage.getItem(SEARCH_INCLUDE_CODE_STORAGE_KEY), false);
  } catch {
    return false;
  }
}

function initialShowTopbarNav(): boolean {
  if (typeof window === "undefined") return false;
  return storedBooleanPreference(window.localStorage.getItem(SHOW_TOPBAR_NAV_STORAGE_KEY), false);
}

function readStored<T extends string>(key: string, allowed: readonly T[], fallback: T): T {
  if (typeof window === "undefined") return fallback;
  const value = window.localStorage.getItem(key);
  return value && (allowed as readonly string[]).includes(value) ? (value as T) : fallback;
}

function initialProjectSort(): ProjectSort {
  return readStored(PROJECT_SORT_STORAGE_KEY, ["name", "size", "recent"] as const, "name");
}

function initialProjectStatusFilter(): ProjectStatusFilter {
  return readStored(PROJECT_STATUS_FILTER_STORAGE_KEY, ["all", "ready", "scanning", "needs-scan"] as const, "all");
}

function initialSessionSort(): SessionSort {
  return readStored(SESSION_SORT_STORAGE_KEY, ["recent", "name"] as const, "recent");
}

function initialProjectAppFilter(): string {
  if (typeof window === "undefined") return "all";
  return window.localStorage.getItem(PROJECT_APP_FILTER_STORAGE_KEY) ?? "all";
}

function initialSessionAppFilter(): string {
  if (typeof window === "undefined") return "all";
  return window.localStorage.getItem(SESSION_APP_FILTER_STORAGE_KEY) ?? "all";
}

function initialDiscoveryIncludeLoose(): boolean {
  if (typeof window === "undefined") return false;
  return window.localStorage.getItem(DISCOVERY_INCLUDE_LOOSE_STORAGE_KEY) === "true";
}

function initialDiscoveryIncludeAgents(): boolean {
  if (typeof window === "undefined") return false;
  return window.localStorage.getItem(DISCOVERY_INCLUDE_AGENTS_STORAGE_KEY) === "true";
}

// The include-options (loose conversations, autonomous agents) that produced the
// CURRENT session inventory. The startup background rediscovery replays these
// instead of the Deep Scan checkbox defaults, so Hermes/Independent groups found
// by "Find Sessions" don't silently vanish on the next launch.
function readInventoryIncludeOptions(): { loose: boolean; agents: boolean } | null {
  if (typeof window === "undefined") return null;
  try {
    const stored = window.localStorage.getItem(INVENTORY_INCLUDE_STORAGE_KEY);
    if (!stored) return null;
    const parsed = JSON.parse(stored) as { loose?: boolean; agents?: boolean };
    return { loose: Boolean(parsed.loose), agents: Boolean(parsed.agents) };
  } catch {
    return null;
  }
}

function persistInventoryIncludeOptions(loose: boolean, agents: boolean) {
  if (typeof window === "undefined") return;
  window.localStorage.setItem(INVENTORY_INCLUDE_STORAGE_KEY, JSON.stringify({ loose, agents }));
  // AI apps see exactly the conversations this list shows: Code Hangar keeps what it includes.
  void api.sessionViewOptionsSet(loose, agents).catch(() => undefined);
}

function initialArchivedCollapsed(): boolean {
  if (typeof window === "undefined") return true;
  // Archived projects start collapsed; only honour an explicit stored "false".
  return window.localStorage.getItem(ARCHIVED_COLLAPSE_STORAGE_KEY) !== "false";
}

// The last discovery report, cached locally so the session grouping and
// Active/Archived split paint instantly on the next launch instead of waiting
// out the (cold-WSL) background rediscovery. Project ids are stable across
// restarts, so cached session→project links stay valid; a fresh discovery
// overwrites this a moment after startup, and Reset clears it.
async function loadCachedDiscoveryReport(): Promise<ProjectDiscoveryReport | null> {
  try {
    // Read the DPAPI-protected snapshot from the backend — never plaintext UI storage.
    const raw = await api.readDiscoverySnapshot();
    if (!raw) return null;
    const parsed = JSON.parse(raw) as { savedAt?: number; report?: ProjectDiscoveryReport };
    return parsed?.report ?? null;
  } catch {
    return null;
  }
}

function normalizeProjectPath(value: string) {
  return value.replace(/[\\/]+$/, "").replace(/\//g, "\\").toLowerCase();
}

// THE session→project matcher, shared by the sidebar session groups, the project
// workspace's Sessions tab and the open-session pane so they can never disagree:
// registered-id link first, then bidirectional slash-normalized path containment.
// The path fallback matters right after a Deep Scan, when the registered-id link
// is stale (discovery ran before the projects were registered).
function findSessionProject(
  session: SessionDiscoveryCandidate,
  projectById: Map<number, ProjectSummary>,
  projectByPath: { project: ProjectSummary; path: string }[]
): ProjectSummary | undefined {
  const linkedId = session.linkedRegisteredProjectIds.find((id) => projectById.has(id));
  if (linkedId != null) return projectById.get(linkedId);
  for (const linked of session.linkedProjectPaths) {
    const p = normalizeProjectPath(linked);
    const hit = projectByPath.find(({ path }) => p === path || p.startsWith(`${path}\\`) || path.startsWith(`${p}\\`));
    if (hit) return hit.project;
  }
  return undefined;
}

// A small colored stamp identifying the owning AI app of a project or session.
function AppBadge({ meta, suffix }: { meta: AppMeta; suffix?: string }) {
  return (
    <span className={`app-badge app-badge--${meta.slug}`} title={`${meta.label}${suffix ?? ""}`}>
      {meta.label}
    </span>
  );
}

// Every app a project belongs to, as compact chips. A folder used in several tools (e.g.
// a project worked on in both Claude and ChatGPT) shows a chip for each, so the "Claude" tag
// is always visible instead of being hidden behind whichever app the badge would otherwise
// pick. The most specific owner leads; the rest follow in stable order.
function AppBadges({ metas, suffix }: { metas: AppMeta[]; suffix?: string }) {
  if (metas.length === 0) return null;
  return (
    <span className="app-badges">
      {metas.map((meta) => (
        <span
          key={meta.slug}
          className={`app-badge app-badge--${meta.slug}`}
          title={`${meta.label}${suffix ?? ""}`}
        >
          {meta.label}
        </span>
      ))}
    </span>
  );
}

function NavigationFlyout({
  primaryView,
  discoverView,
  disabled,
  onOverview,
  onDiscover,
  onRecovery,
  onSettings,
  settingsBadge = null
}: {
  primaryView: PrimaryView;
  discoverView: DiscoverView;
  disabled?: boolean;
  onOverview: () => void;
  onDiscover: () => void;
  onRecovery: () => void;
  onSettings: () => void;
  settingsBadge?: NavCountBadge | null;
}) {
  const [open, setOpen] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  const close = useCallback((restoreFocus = false) => {
    setOpen(false);
    if (restoreFocus) triggerRef.current?.focus();
  }, []);

  const focusFirstDestination = useCallback(() => {
    window.requestAnimationFrame(() => {
      containerRef.current
        ?.querySelector<HTMLButtonElement>('.brand-flyout button:not(:disabled)')
        ?.focus();
    });
  }, []);

  useEffect(() => {
    if (!open) return;
    const handleOutsidePointer = (event: PointerEvent) => {
      if (event.target instanceof Node && !containerRef.current?.contains(event.target)) {
        close();
      }
    };
    const handleEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      close(true);
    };
    document.addEventListener("pointerdown", handleOutsidePointer);
    document.addEventListener("keydown", handleEscape);
    return () => {
      document.removeEventListener("pointerdown", handleOutsidePointer);
      document.removeEventListener("keydown", handleEscape);
    };
  }, [close, open]);

  const choose = useCallback((destination: () => void) => () => {
    close(true);
    destination();
  }, [close]);

  return (
    <div className="brand-menu" ref={containerRef}>
      <button
        ref={triggerRef}
        className="brand-mark"
        type="button"
        aria-label={open ? "Close menu" : "Open menu"}
        aria-expanded={open}
        aria-controls="primary-navigation-flyout"
        data-help="Open the menu: Projects, Review & clean, Recovery and Settings. It works even when the sidebar is hidden."
        onClick={() => setOpen((current) => !current)}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown") {
            event.preventDefault();
            setOpen(true);
            focusFirstDestination();
          } else if (event.key === "Escape" && open) {
            event.preventDefault();
            close(true);
          }
        }}
      >
        <MenuIcon size={16} aria-hidden="true" />
        <span className="brand-mark-label">Menu</span>
      </button>
      <nav
        id="primary-navigation-flyout"
        className="brand-flyout"
        aria-label="Menu"
        hidden={!open}
      >
        <PrimaryNavButtons
          primaryView={primaryView} discoverView={discoverView}
          disabled={disabled}
          onOverview={choose(onOverview)}
          onDiscover={choose(onDiscover)}
          onRecovery={choose(onRecovery)}
          onSettings={choose(onSettings)}
          settingsBadge={settingsBadge}
          settingsHelp={SETTINGS_NAV_HELP}
        />
      </nav>
    </div>
  );
}

type ShellOpenChoice = Exclude<ShellOpenMode, "known"> | "cancel";

interface ShellViewerSession {
  rootId: number;
  project: ProjectSummary;
  inputPath: string;
  scanJobId?: string | null;
  temporary: boolean;
  ready: boolean;
}

interface PendingShellOpenRequest {
  sequence: number;
  path: string;
  /** One Explorer event (or one in-app pick) is one batch; every path in it opens. */
  batchId: number;
  /** Shown in Viewer already (an unknown file), so it is never dropped. */
  directFileOpen: boolean;
  /** Checked against your projects before the first frame, when the list was already open. */
  preInspected: OpenTargetInspection | null;
  previewSelectionSequence: number;
  intentGeneration: number;
}

interface ShellOpenChoiceRequest {
  sequence: number;
  resolve: (choice: ShellOpenChoice) => void;
}

export function App() {
  useEffect(() => {
    // Quick open, Commands and the confirmation load on demand; fetch them once
    // the first screen is painted so the first Ctrl+P or Ctrl+K opens at once.
    let cancelled = false;
    void afterFirstPaint().then(() => {
      if (!cancelled) void import("./views/AppDialogs").catch(() => undefined);
    });
    return () => {
      cancelled = true;
    };
  }, []);
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [projectsFromCache, setProjectsFromCache] = useState(false);
  const [inventoryReady, setInventoryReady] = useState(false);
  const [shellOpenRevision, setShellOpenRevision] = useState(0);
  const shellOpenProcessingRef = useRef(false);
  const shellOpenDrainPromiseRef = useRef<Promise<void> | null>(null);
  const shellOpenReconcileTailRef = useRef<Promise<void>>(Promise.resolve());
  const shellOpenRequestSequenceRef = useRef(0);
  const shellOpenLatestRequestSequenceRef = useRef(0);
  const shellOpenIntentGenerationRef = useRef(0);
  const shellViewerCloseGenerationRef = useRef(0);
  const shellViewerRetirementRef = useRef<ShellViewerSession | null>(null);
  const shellViewerDisposalsRef = useRef<Map<number, Promise<void>>>(new Map());
  const shellOpenRerunRef = useRef(false);
  const shellOpenBatchIdRef = useRef(0);
  const inAppOpenQueueRef = useRef<string[]>([]);
  // Windows file associations are explicit read requests. Once one arrives it
  // owns the startup route; slower catalog hydration must never cover the file
  // with the tutorial, Overview, or an older project snapshot.
  const shellOpenHasPriorityRef = useRef(false);
  const shellScanWaitersRef = useRef<Map<string, Promise<ScanStatus>>>(new Map());
  const shellDiscoveryRefreshJobsRef = useRef<Set<string>>(new Set());
  const transientShellNodeIdsRef = useRef<Map<string, number>>(new Map());
  const nextTransientShellNodeIdRef = useRef(-1);
  const shellOpenChoiceResolverRef = useRef<ShellOpenChoiceRequest | null>(null);
  const [shellOpenChoice, setShellOpenChoice] = useState<OpenTargetInspection | null>(null);
  const [shellViewer, setShellViewer] = useState<ShellViewerSession | null>(null);
  // Sidebar: Projects (the list) or Explorer (every folder on the PC's drives, with
  // sizes and project colors).
  const [sidebarMode, setSidebarModeState] = useState<"projects" | "explorer">(() => {
    try {
      return window.localStorage.getItem("codehangar.sidebar.mode") === "explorer" ? "explorer" : "projects";
    } catch {
      return "projects";
    }
  });
  const setSidebarMode = useCallback((mode: "projects" | "explorer") => {
    setSidebarModeState(mode);
    try {
      window.localStorage.setItem("codehangar.sidebar.mode", mode);
    } catch {
      // Remembering the choice is a convenience only.
    }
  }, []);
  // Nothing measures a drive unasked (browse first, measure on request),
  // so nothing bumps this; the Explorer announces its own measurements with an event.
  const explorerMeasureSignal = 0;
  const shellViewerRef = useRef<ShellViewerSession | null>(null);
  // Viewer: a file or folder opened from outside your projects. It has its own
  // state and never touches projects, tabs, the selected project, the preview
  // or Recent; while it is open the workspace is hidden, not changed.
  // A file reached from inside Viewer (a folder row, a link) is checked against
  // your projects too: a folder outside them can still hold one of them.
  const viewerCheckPathRef = useRef<ViewerPathCheck | null>(null);
  const standalone = useStandaloneSession(undefined, {
    checkPath: (path) => viewerCheckPathRef.current ? viewerCheckPathRef.current(path) : Promise.resolve({ status: "unavailable" })
  });
  const {
    openFromWindows: openInViewer,
    openFolderFromWindows: openFolderInViewer,
    markResolved: markViewerResolved,
    markListUnavailable: markViewerListUnavailable,
    handOff: handOffFromViewer,
    isOpenInViewer,
    exit: exitViewer,
    stateRef: viewerStateRef,
    unkeptCount: viewerUnkeptCount,
    unkeptNames: viewerUnkeptNames,
    markCheckFailed: markViewerCheckFailed,
    hasUnsavedChanges: viewerHasUnsavedChanges
  } = standalone;
  const standaloneRef = useRef(false);
  standaloneRef.current = standalone.session !== null;
  const viewerActive = shellViewer !== null || standalone.session !== null;
  const inventoryReadyRef = useRef(false);
  inventoryReadyRef.current = inventoryReady;
  const [shellViewerClosing, setShellViewerClosing] = useState(false);
  const [shellIntegration, setShellIntegration] = useState<ShellIntegrationStatus | null>(null);
  const [shellIntegrationBusy, setShellIntegrationBusy] = useState(false);
  const [shellIntegrationError, setShellIntegrationError] = useState<string | null>(null);
  const [selectedProjectId, setSelectedProjectId] = useState<number | null>(null);
  const selectedProjectIdRef = useRef<number | null>(null);
  // Whole-list reads of the projects finish in any order; an older one (taken
  // while a scan still ran) never replaces a newer one. See projectListOrder.ts.
  const projectListOrderRef = useRef(createProjectListOrder());
  const {
    state: projectWorkspace,
    beginProject,
    loadProjectData,
    loadTreeChildren: loadProjectTreeChildren,
    toggleExpanded: toggleExpandedTree,
    revealNode: revealProjectNode,
    refreshNodeRows: refreshProjectNodeRows
  } = useProjectWorkspace();
  const { treePages, expandedTree, treeLoading, contextFiles, gitStatus } = projectWorkspace;
  const [preview, setPreview] = useState<FilePreview | null>(null);
  const [folderExplanation, setFolderExplanation] = useState<FolderExplanation | null>(null);
  const [relationships, setRelationships] = useState<NodeRelationships | null>(null);
  const [relationshipsMembership, setRelationshipsMembership] = useState<string | null>(null);
  // Bumped when a scan finishes, so a links answer that started before it is dropped.
  const relationshipsGenerationRef = useRef(0);
  const [relationshipsLoading, setRelationshipsLoading] = useState(false);
  const [graphMap, setGraphMap] = useState<GraphMap | null>(null);
  const [graphMapLoading, setGraphMapLoading] = useState(false);
  const [graphMapError, setGraphMapError] = useState<string | null>(null);
  const [graphMapRevision, setGraphMapRevision] = useState(0);
  const [graphMapExpansion, setGraphMapExpansion] = useState<GraphMapExpansionState>({
    status: "idle",
    loadedItems: 0,
    totalItems: 0,
    message: null
  });
  const [previewMode, setPreviewMode] = useState<PreviewMode>("rendered");
  // The mode on screen now, for late replacements that must not flip Source back to Rendered.
  const previewModeRef = useRef<PreviewMode>(previewMode);
  previewModeRef.current = previewMode;
  // Preserve each file's draft and its original bytes across navigation. Drafts
  // never enter plaintext browser storage or replace their baseline on refresh.
  const [fileDrafts, dispatchFileDraft] = useFileDrafts();
  const activeDraftKey = preview ? fileDraftKey(preview.projectId, preview.nodeId) : null;
  const activeDraft = activeDraftKey ? fileDrafts[activeDraftKey] : undefined;
  const editDraft = activeDraft?.text ?? null;
  const unsavedDrafts = useMemo(() => Object.values(fileDrafts).filter(hasDraftChanges), [fileDrafts]);
  const valueDrafts = useValueDraftSummaries();
  const unsavedDraftCount = unsavedDrafts.length + valueDrafts.reduce((count, file) => count + file.draftCount, 0);
  const [draftsVisible, setDraftsVisible] = useState(false);
  const [learningFocus, setLearningFocus] = useState<{ section: LearningSection; request: number } | null>(null);
  const nativeClosePendingRef = useRef(false);
  const setEditDraft = useCallback((text: string) => {
    if (activeDraftKey && !nativeClosePendingRef.current) dispatchFileDraft({ type: "change", key: activeDraftKey, text });
  }, [activeDraftKey, dispatchFileDraft]);
  const [editSaving, setEditSaving] = useState(false);
  const [editUndo, setEditUndo] = useState<{ nodeId: number; projectId: number; previous: string; applied: string } | null>(null);
  const [tabs, setTabs] = useState<OpenTab[]>([]);
  const [draggedTabNodeId, setDraggedTabNodeId] = useState<number | null>(null);
  const [tabDropTargetNodeId, setTabDropTargetNodeId] = useState<number | null>(null);
  const [backStack, setBackStack] = useState<FileHistoryEntry[]>([]);
  const [forwardStack, setForwardStack] = useState<FileHistoryEntry[]>([]);
  const historyNavigationSeq = useRef(0);
  const [quickOpenVisible, setQuickOpenVisible] = useState(false);
  const quickOpenButtonRef = useRef<HTMLButtonElement>(null);
  const quickOpenReturnFocusRef = useRef<HTMLElement | null>(null);
  const [commandVisible, setCommandVisible] = useState(false);
  const commandButtonRef = useRef<HTMLButtonElement>(null);
  const commandReturnFocusRef = useRef<HTMLElement | null>(null);
  const [addProjectsVisible, setAddProjectsVisible] = useState(false);
  const [startOverWelcomeNotice, setStartOverWelcomeNotice] = useState<StartOverWelcome | null>(null);
  // Find all my projects' Stop: read between steps (reading the AI apps' lists,
  // adding each project, starting the scan). cancelScan is declared further
  // down, so the flow reaches it through this ref.
  const deepScanStopRef = useRef(false);
  const cancelScanRef = useRef<(jobId: string) => Promise<void>>(async () => undefined);
  // First-run onboarding hands off to Deep Scan; a later replay is read-only and
  // returns to the exact route/history it started from.
  const [tourMode, setTourMode] = useState<GuidedTourMode | null>(null);
  const tourActive = tourMode !== null;
  const [learningTutorialId, setLearningTutorialId] = useState<LearningTutorialId | null>(null);
  const [completedLearningTutorials, setCompletedLearningTutorials] = useState<LearningTutorialId[]>(storedLearningProgress);
  const [deepScanIncludeLoose, setDeepScanIncludeLoose] = useState(initialDiscoveryIncludeLoose);
  const [deepScanIncludeAgents, setDeepScanIncludeAgents] = useState(initialDiscoveryIncludeAgents);
  // Which AI tools were detected on this PC (drives the Deep Scan UI so it lists
  // only what's actually installed), and whether the user has opted into scanning
  // WSL (off by default — the app never touches wsl.exe unless this is on).
  const [installedApps, setInstalledApps] = useState<InstalledApp[]>([]);
  const [installedAppsLoading, setInstalledAppsLoading] = useState(true);
  const [installedAppsError, setInstalledAppsError] = useState<string | null>(null);
  const [wslScanChoice, setWslScanChoice] = useState(false);
  const [wslPreferencePending, setWslPreferencePending] = useState(false);
  const [wslPreferenceError, setWslPreferenceError] = useState<string | null>(null);
  const wslConfirmedChoiceRef = useRef(false);
  const wslRequestedChoiceRef = useRef(false);
  const wslPreferenceSequenceRef = useRef(0);
  const installedAppsSequenceRef = useRef(0);
  const wslPreferenceApplyRef = useRef<Promise<boolean> | null>(null);
  const [deepScanProgress, setDeepScanProgress] = useState<DeepScanProgress | null>(null);
  const [deepScanOverlayVisible, setDeepScanOverlayVisible] = useState(false);
  // Set by Open my projects on the Find all my projects end card. By then a
  // project is always selected (the scan's reload or the tour picks one), so
  // this is what lets the Overview show "Your projects are ready" right after
  // the first search. Cleared as soon as the person leaves the Overview.
  const [readyCardPending, setReadyCardPending] = useState(false);
  const deepScanOverlayVisibleRef = useRef(false);
  // A folder search's result (the banner on Find projects), and the folders
  // added since Code Hangar opened, which stay listed there as "Added · Open".
  const [folderSearchResult, setFolderSearchResult] = useState<DiscoveryFolderSearch | null>(null);
  const [recentlyAddedCandidatePaths, setRecentlyAddedCandidatePaths] = useState<ReadonlySet<string>>(() => new Set<string>());
  const [resetAllVisible, setResetAllVisible] = useState(false);
  const [removeProjectTarget, setRemoveProjectTarget] = useState<ProjectSummary | null>(null);
  // Explain with AI target; authorization is always resolved from nodeId (file) or gated
  // on the exact bytes (text selection) in Rust. The panel is non-blocking: it lives docked in the
  // right column or popped out into a floating window, and the result persists in the aiTasks store.
  const [aiExplainTarget, setAiExplainTarget] = useState<AiExplainTarget | null>(null);
  const acceptanceAiPanelOpened = useRef(false);
  const [aiExplainDocked, setAiExplainDocked] = useState(true);
  // Edge card collapsed to a thin strip (tool views only); reset open on a new target.
  const [aiExplainCollapsed, setAiExplainCollapsed] = useState(false);
  const [aiExplainPos, setAiExplainPos] = useState<{ x: number; y: number }>({ x: 140, y: 96 });
  const openExplain = useCallback((target: AiExplainTarget) => {
    setAiExplainTarget(target);
    setAiExplainDocked(true);
  }, []);

  // The feedback ladder's top rung. Most actions in this app end as one line in
  // the footer; a moment is for the few whose result is NOT where the user is
  // looking, or that have an obvious next step to offer.
  const { moments, showMoment, dismissMoment } = useMoments();

  // An AI read runs detached from the panel on purpose - close it, navigate, and
  // the answer is still there when you return. A notice says it has arrived;
  // without one, the answer sits in the store until the panel is reopened and
  // the request looks dropped.
  const aiTasks = useAiTasks();
  const aiWatchedRuns = useRef<AiWatchedRuns>(new Map());
  useEffect(() => {
    // Both lenses of the open target count as visible: the panel switches
    // between them in place, so either could be the one already on screen.
    const visibleKeys = new Set(
      aiExplainTarget ? [aiExplainKey(aiExplainTarget, "explain"), aiExplainKey(aiExplainTarget, "review")] : []
    );
    const { notices, watched } = aiCompletionNotices(aiTasks, aiWatchedRuns.current, visibleKeys);
    aiWatchedRuns.current = watched;
    for (const notice of notices) {
      showMoment({
        title: notice.title,
        detail: notice.detail,
        tone: notice.failed ? "attention" : "success",
        action: notice.reopen ? { label: "Read it", run: () => openExplain(notice.reopen!) } : undefined
      });
    }
  }, [aiTasks, aiExplainTarget, openExplain, showMoment]);
  // AI-assisted correction is restricted to one explicit selection. Rust owns the proposal,
  // unique anchor, whole-file CAS, verified snapshot and durable edit-session id.
  const [rewriteTarget, setRewriteTarget] = useState<RewriteTarget | null>(null);
  const [rewriteFileName, setRewriteFileName] = useState("");
  const [unlockedChangeProjectId, setUnlockedChangeProjectId] = useState<number | null>(null);
  // The Windows "turn on editing" Yes lasts only while editing is on: the moment it
  // goes off (Turn off editing, another project, a failed open), saves ask again.
  useEffect(() => {
    if (unlockedChangeProjectId === null) void api.editingSessionEnd().catch(() => undefined);
  }, [unlockedChangeProjectId]);
  const [changeUnlockTarget, setChangeUnlockTarget] = useState<ProjectSummary | null>(null);
  const [changeUnlockNext, setChangeUnlockNext] = useState<ChangeUnlockNext | null>(null);
  // When a unified "Remove project" also asks to forget from Code Hangar AND delete the
  // folder, we defer the Code Hangar unregister until the disk move actually completes
  // (the disk flow needs the live project node to build its plan). A scan-root project
  // unregisters by root; an orphan project unregisters by node.
  const pendingPostMoveUnregister = useRef<PendingProjectRemoval | null>(null);
  const [previewSession, setPreviewSession] = useState<SessionDiscoveryCandidate | null>(null);
  const [sessionPreview, setSessionPreview] = useState<SessionPreview | null>(null);
  const [sessionPreviewLoading, setSessionPreviewLoading] = useState(false);
  const [sessionPreviewLoadKind, setSessionPreviewLoadKind] = useState<SessionPreviewLoadKind | null>(null);
  // A conversation opened from Search inside files: the words to find in it, and how far
  // into the file they are, so it opens loaded up to them.
  const [sessionFind, setSessionFind] = useState<{ path: string; words: string; matchBytes: number | null } | null>(null);
  const sessionFindRef = useRef<{ path: string; words: string; matchBytes: number | null } | null>(null);
  /** The found conversation already loaded back to its words (path|matchBytes), so it happens once. */
  const sessionFindReloadedRef = useRef<string | null>(null);
  const [sessionPreviewError, setSessionPreviewError] = useState<string | null>(null);
  const [sessionRevealing, setSessionRevealing] = useState(false);
  const [quickQuery, setQuickQuery] = useState("");
  const [quickResults, setQuickResults] = useState<QuickOpenResult[]>([]);
  const [quickSearchStatus, setQuickSearchStatus] = useState<QuickOpenSearchStatus>("idle");
  const [documentQuery, setDocumentQuery] = useState("");
  const [documentScope, setDocumentScope] = useState<DocumentSearchScope>("current");
  const [documentProjectInput, setDocumentProjectInput] = useState("");
  const [documentKind, setDocumentKind] = useState<"context" | "markdown" | "all">("context");
  const [documentPathFilter, setDocumentPathFilter] = useState("");
  const [documentNameFilter, setDocumentNameFilter] = useState("");
  const [documentLimit, setDocumentLimit] = useState(10);
  const [documentHits, setDocumentHits] = useState<DocumentHit[]>([]);
  const [documentSearchTruncated, setDocumentSearchTruncated] = useState(false);
  // Settings: Include code starts on for every search. Each search can still choose how deep it reads.
  const [searchIncludeCodeDefault, setSearchIncludeCodeDefaultState] = useState(initialSearchIncludeCode);
  const [documentSearchLevel, setDocumentSearchLevel] = useState<DocumentSearchLevel>(() => initialSearchIncludeCode() ? "code" : "docs");
  const documentIncludeCode = documentSearchLevel === "code" || documentSearchLevel === "conversations";
  const [codeSearching, setCodeSearching] = useState(false);
  const [deepSearching, setDeepSearching] = useState(false);
  const [deepSearchStatus, setDeepSearchStatus] = useState<DeepSearchStatus | null>(null);
  const [deepSearchNote, setDeepSearchNote] = useState<string | null>(null);
  const deepSearchJob = useRef<string | null>(null);
  // Search everything also reads generated folders (node_modules, build output, caches). Off each time.
  const [deepSearchIncludeGenerated, setDeepSearchIncludeGenerated] = useState(false);
  const [codeSearchTruncated, setCodeSearchTruncated] = useState(false);
  const [codeSearchNote, setCodeSearchNote] = useState<string | null>(null);
  const [documentSearchDuration, setDocumentSearchDuration] = useState<number | null>(null);
  const [documentSearching, setDocumentSearching] = useState(false);
  const [documentSearchRan, setDocumentSearchRan] = useState(false);
  const [documentSearchError, setDocumentSearchError] = useState<string | null>(null);
  const [documentSearchCriteria, setDocumentSearchCriteria] = useState<string | null>(null);
  const [recentItems, setRecentItems] = useState<RecentItem[]>([]);
  const [pinnedItems, setPinnedItems] = useState<PinnedItem[]>([]);
  const [roots, setRoots] = useState<ScanRoot[]>([]);
  const [zones, setZones] = useState<ProtectedZone[]>([]);
  const [security, setSecurity] = useState<SecurityStatus | null>(null);
  // The tools one project's shortcut opens, and whether a window is being asked for. Null
  // means this build has no shortcut at all (the strict core build), not "nothing chosen".
  const [cliShortcut, setCliShortcut] = useState<CliShortcutState | null>(null);
  const [cliShortcutBusy, setCliShortcutBusy] = useState(false);
  // Each project's own tools, so a project's right-click menu can be honest about that project
  // without opening it first. The dialog is opened for one project at a time.
  const [cliToolCache, setCliToolCache] = useState<Record<number, CliShortcutState>>({});
  const [cliToolsTarget, setCliToolsTarget] = useState<ProjectSummary | null>(null);
  const cliShortcutPrimaryLabel = cliShortcutPrimary(cliShortcut)?.label ?? null;
  const [watcherStatus, setWatcherStatus] = useState<WatcherStatus | null>(null);
  const [resourceProfile, setResourceProfile] = useState<SystemResourceProfile | null>(null);
  const [resourceProfileLoading, setResourceProfileLoading] = useState(false);
  const [resourceProfileError, setResourceProfileError] = useState<string | null>(null);
  const [recoveryState, setRecoveryState] = useState<RecoveryPending | null>(null);
  const [recoveryFrozen, setRecoveryFrozen] = useState(false);
  const [recoveryResolving, setRecoveryResolving] = useState<RecoveryResolveDecision | null>(null);
  // Set once the person pressed Check this session: a Recycle Bin send that is
  // still open afterwards gets its three choices.
  const [recycleCheckedOnce, setRecycleCheckedOnce] = useState(false);
  const [dashboard, setDashboard] = useState<DashboardSummary | null>(null);
  const [adapters, setAdapters] = useState<AdapterSummary[]>([]);
  const [dashboardLoading, setDashboardLoading] = useState(false);
  // Bumped whenever a scan finishes, because a finished scan is exactly what
  // makes the footprint totals wrong. The ref records which revision the loaded
  // dashboard reflects, so the space view can tell "we already have a number"
  // apart from "we already have the CURRENT number" — otherwise a project
  // rescanned from inside the project keeps showing its old size under
  // the words "Complete known scan".
  const [footprintRevision, setFootprintRevision] = useState(0);
  const dashboardFootprintRevisionRef = useRef(-1);
  // The footprint revision whose load failed. The auto-load effects leave it
  // alone (no retry loop) until Retry is pressed or the revision changes.
  const dashboardFailedRevisionRef = useRef<number | null>(null);
  const [dashboardLoadError, setDashboardLoadError] = useState<string | null>(null);
  const [orphanCandidates, setOrphanCandidates] = useState<OrphanCandidates | null>(null);
  const [orphanStatusByMembership, setOrphanStatusByMembership] = useState<Record<string, OrphanStatus>>({});
  const [lostProjectCandidates, setLostProjectCandidates] = useState<LostProjectCandidates | null>(null);
  const [projectDiscoveryReport, setProjectDiscoveryReport] = useState<ProjectDiscoveryReport | null>(null);
  const discoveryConversationListRef = useRef<DiscoveryConversationList | null>(null);
  // Startup/cache refresh may hydrate results only until a user owns discovery.
  // A late global report must never replace a selected-folder report.
  const discoveryHasUserRequestRef = useRef(false);
  // The left-sidebar Sessions list is its own inventory, populated only by
  // "Find Sessions". Project discovery (Find Projects / Deep Scan) never writes
  // here, so it can't bleed into the sidebar — it only fills each project's own
  // Sessions tab (selectedProjectSessions, from the project report).
  const [sessionInventory, setSessionInventory] = useState<SessionDiscoveryCandidate[]>([]);
  const [sessionInventoryState, setSessionInventoryState] = useState<SessionInventoryState>("restoring");
  // Whether the list on screen came from a search that may have missed conversations.
  // A search's state ("fresh" or "partial") sets it with the list; any other state keeps
  // the list on screen and this with it, so a list kept as "cached" keeps its "+".
  const [sessionListMayMiss, setSessionListMayMiss] = useState(false);
  useEffect(() => {
    setSessionListMayMiss((current) => sessionListMayMissAfter(sessionInventoryState, current));
  }, [sessionInventoryState]);
  const [sessionInventoryRefreshing, setSessionInventoryRefreshing] = useState(true);
  const [sessionInventoryError, setSessionInventoryError] = useState<string | null>(null);
  const [sessionTitleOverrides, setSessionTitleOverrides] = useState<Record<string, string>>({});
  const [projectDiscoveryLoading, setProjectDiscoveryLoading] = useState(false);
  const [projectDiscoveryError, setProjectDiscoveryError] = useState<string | null>(null);
  const [orphanMode, setOrphanMode] = useState<"lost" | "assets">("lost");
  const [orphanLoading, setOrphanLoading] = useState(false);
  const [orphanSearchError, setOrphanSearchError] = useState<string | null>(null);
  const [lostSearchCriteria, setLostSearchCriteria] = useState<string | null>(null);
  const [assetSearchCriteria, setAssetSearchCriteria] = useState<string | null>(null);
  const [orphanActiveSearchCriteria, setOrphanActiveSearchCriteria] = useState<string | null>(null);
  const [fileOrphanLoading, setFileOrphanLoading] = useState(false);
  const [orphanScope, setOrphanScope] = useState<"current" | "all">("current");
  const [orphanAutoRunSeq, setOrphanAutoRunSeq] = useState(0);
  // Files with no known links and Forgotten projects each keep their own size
  // filter. Forgotten projects start at Any size, so small code projects aren't
  // hidden (the page says Any size can take a while).
  const [assetMinPreset, setAssetMinPreset] = useState("100m");
  const [assetCustomMiB, setAssetCustomMiB] = useState(100);
  const [lostMinPreset, setLostMinPreset] = useState("0");
  const [lostCustomMiB, setLostCustomMiB] = useState(100);
  // The size filter of the page that's open (orphanMode is declared above).
  const orphanMinPreset = orphanMode === "lost" ? lostMinPreset : assetMinPreset;
  const setOrphanMinPreset = orphanMode === "lost" ? setLostMinPreset : setAssetMinPreset;
  const orphanCustomMiB = orphanMode === "lost" ? lostCustomMiB : assetCustomMiB;
  const setOrphanCustomMiB = orphanMode === "lost" ? setLostCustomMiB : setAssetCustomMiB;
  const [orphanAssetKind, setOrphanAssetKind] = useState("all");
  const [orphanMinConfidence, setOrphanMinConfidence] = useState("Low");
  const [orphanIncludePartial, setOrphanIncludePartial] = useState(false);
  const [lostStalePreset, setLostStalePreset] = useState("any");
  const [lostSignals, setLostSignals] = useState<string[]>([]);
  const [lostKeyword, setLostKeyword] = useState("");
  const [savedLostPresets, setSavedLostPresets] = useState<LostPreset[]>([]);
  const savedLostPresetsRef = useRef<LostPreset[]>([]);
  const lostPresetSaveGenerationRef = useRef(0);
  const [lostPresetsReady, setLostPresetsReady] = useState(false);
  const [lostPresetName, setLostPresetName] = useState("");
  const [duplicateCandidates, setDuplicateCandidates] = useState<DuplicateCandidates | null>(null);
  const [duplicateLoading, setDuplicateLoading] = useState(false);
  const [duplicateHasRun, setDuplicateHasRun] = useState(false);
  const [duplicateSearchError, setDuplicateSearchError] = useState<string | null>(null);
  const [duplicateSearchCriteria, setDuplicateSearchCriteria] = useState<string | null>(null);
  const [duplicateScope, setDuplicateScope] = useState<"file" | "current" | "all">("current");
  const [duplicateMinPreset, setDuplicateMinPreset] = useState("10m");
  const [duplicateCustomMiB, setDuplicateCustomMiB] = useState(10);
  const [duplicateFileKind, setDuplicateFileKind] = useState("all");
  const [duplicateLimit, setDuplicateLimit] = useState(25);
  const [duplicateConfirmState, setDuplicateConfirmState] = useState<DuplicateConfirmStateMap>({});
  const [operationPlan, setOperationPlan] = useState<OperationPlan | null>(null);
  const [riskReport, setRiskReport] = useState<RiskReport | null>(null);
  const [planLoading, setPlanLoading] = useState(false);
  // Why the last cleanup check didn't run or finish, shown on the Cleanup check page
  // itself: the status bar cuts a long reason after a few words.
  const [planFailure, setPlanFailure] = useState<string | null>(null);
  const [reportError, setReportError] = useState<string | null>(null);
  const [foldersActionError, setFoldersActionErrorState] = useState<string | null>(null);
  const [planJobId, setPlanJobId] = useState<string | null>(null);
  const [planJobStatus, setPlanJobStatus] = useState<PlanPreviewStatus | null>(null);
  const [planTargetNode, setPlanTargetNode] = useState<{ nodeId: number; label: string; kind: string } | null>(null);
  // Which project, folder or file the running cleanup check is for (read only
  // while a check runs), and the running job, for callbacks that outlive a render.
  const planInFlightTargetRef = useRef<number | null>(null);
  const planJobIdRef = useRef<string | null>(null);
  useEffect(() => {
    planJobIdRef.current = planJobId;
  }, [planJobId]);
  // The finished cleanup check a Second opinion reads (AI Connector only; null otherwise).
  const secondOpinionPlanJob = SecondOpinionSlot && planJobStatus?.state === "completed" ? planJobStatus.jobId : null;
  const moveSecondOpinion = secondOpinionPlanJob ? secondOpinionFor({ kind: "reviewMove", planJobId: secondOpinionPlanJob }) : undefined;
  // In-app confirmation modal. We do NOT use window.confirm: in the Tauri webview it is routed
  // to plugin:dialog|confirm and blocked by the capability ACL ("not allowed by ACL"), which
  // silently broke every destructive confirmation. This promise-based modal has no ACL
  // dependency and works the same in the core and mutation builds.
  const [confirmRequest, setConfirmRequest] = useState<{
    message: string;
    confirmLabel: string;
    cancelLabel?: string;
    tone: "primary" | "danger";
    acknowledgeLabel?: string;
    /** Optional content under the message (an advice slot); the buttons never depend on it. */
    extra?: ReactNode;
    resolve: (ok: boolean) => void;
  } | null>(null);
  const requestConfirm = useCallback(
    (
      message: string,
      options: { confirmLabel?: string; cancelLabel?: string; tone?: "primary" | "danger"; acknowledgeLabel?: string; extra?: ReactNode } = {}
    ) => new Promise<boolean>((resolve) => setConfirmRequest((current) => {
      // A newer confirmation replaces one that is still open. Answer the old one
      // as cancelled, so the action waiting on it stops and lets go of the busy
      // state instead of waiting forever.
      current?.resolve(false);
      return {
        message,
        confirmLabel: options.confirmLabel ?? "Confirm",
        cancelLabel: options.cancelLabel,
        tone: options.tone ?? "primary",
        acknowledgeLabel: options.acknowledgeLabel,
        extra: options.extra,
        resolve
      };
    })),
    []
  );
  const resolveConfirm = useCallback((ok: boolean) => {
    setConfirmRequest((current) => {
      current?.resolve(ok);
      return null;
    });
  }, []);
  // Remove from Code Hangar (list only) asks what happens to the project's
  // notes and comments: keep them (they come back when the same folder is added
  // again) or delete them. Resolves with the choice, or null when cancelled.
  const [listRemovalRequest, setListRemovalRequest] = useState<{
    message: string;
    loadSummary: (() => Promise<ProjectRemovalSummary>) | null;
    resolve: (choice: ListRemovalChoice | null) => void;
  } | null>(null);
  const requestListRemoval = useCallback(
    (message: string, projectId: number | null) => new Promise<ListRemovalChoice | null>((resolve) => setListRemovalRequest((current) => {
      // A newer request replaces one still open; the old one reads as cancelled.
      current?.resolve(null);
      return {
        message,
        loadSummary: projectId != null ? () => api.projectRemovalSummary(projectId) : null,
        resolve
      };
    })),
    []
  );
  const resolveListRemoval = useCallback((choice: ListRemovalChoice | null) => {
    setListRemovalRequest((current) => {
      current?.resolve(choice);
      return null;
    });
  }, []);
  const [reportLoading, setReportLoading] = useState(false);
  const [mutationAvailable, setMutationAvailable] = useState(false);
  const [mutationCapabilityCheck, setMutationCapabilityCheck] = useState<CapabilityCheckState>("checking");
  const fileActions = mutationCapabilityCheck === "ready" ? mutationAvailable : null;
  const [finalRemovePreview, setFinalRemovePreview] = useState<FinalRemoveBatchPreview | null>(null);
  const [finalRemovePreviewLoading, setFinalRemovePreviewLoading] = useState(false);
  const [finalRemoveUnavailableReason, setFinalRemoveUnavailableReason] = useState<string | null>(null);
  const [finalRemoveReview, setFinalRemoveReview] = useState<{ preview: FinalRemoveBatchPreview; scope: FinalRemoveScope; onlyEntryIds?: number[] } | null>(null);
  const [restoreAllProgress, setRestoreAllProgress] = useState<RecoveryRestoreAllProgress | null>(null);
  const [restoreAllResult, setRestoreAllResult] = useState<RecoveryRestoreAllResult | null>(null);
  const restoreAllStopRef = useRef(false);
  // The latest restore result of each file that is still in the recovery folder (entry id).
  const [restoreRowOutcomes, setRestoreRowOutcomes] = useState<ReadonlyMap<number, RecoveryRestoreAllOutcome>>(() => new Map());
  const [recoveryFocusPath, setRecoveryFocusPath] = useState<string | null>(null);
  const [finalRemoveProgress, setFinalRemoveProgress] = useState<FinalRemoveBatchProgress | null>(null);
  const [finalRemoveResult, setFinalRemoveResult] = useState<FinalRemoveBatchResult | null>(null);
  const [finalRemoveError, setFinalRemoveError] = useState<string | null>(null);
  const [finalRemoveJobId, setFinalRemoveJobId] = useState<string | null>(null);
  const [finalRemoveBatchId, setFinalRemoveBatchId] = useState<string | null>(null);
  const [finalRemoveExecutionUnknown, setFinalRemoveExecutionUnknown] = useState(false);
  const [automationStatus, setAutomationStatus] = useState<AutomationStatus | null>(null);
  const [automationAgents, setAutomationAgents] = useState<AutomationAgentSummary[]>([]);
  const [automationActivity, setAutomationActivity] = useState<AutomationActivityEntry[]>([]);
  const [automationCredential, setAutomationCredential] = useState<AutomationCredential | null>(null);
  const [automationCliPairing, setAutomationCliPairing] = useState<AutomationCliPairing | null>(null);
  // One busy flag for both panels on purpose: the backend doesn't queue these commands, and
  // the CLI and Manual panels write the same list of tools, so one action runs at a time.
  // Each panel keeps its own error, so a failure in one isn't shown in the other.
  const [automationBusy, setAutomationBusy] = useState(false);
  const [automationErrors, setAutomationErrors] = useState<AutomationPanelErrors>({ cli: null, manual: null });
  const setAutomationError = useCallback((panel: AutomationPanel | "both", message: string | null) => {
    setAutomationErrors((current) => withAutomationPanelError(current, panel, message));
  }, []);
  // The last reversible "remove from AI apps" action, so the status bar can offer Undo.
  const [appRemovalUndo, setAppRemovalUndo] = useState<{ name: string; id: string } | null>(null);
  const [appRemovals, setAppRemovals] = useState<PersistedAppRemoval[]>([]);
  // Feedback follows the latest request; list reads follow actual state changes,
  // including an older mutation that finishes after a newer request has started.
  const appRemovalStateRef = useRef({ request: 0, list: 0 });
  const [mutationBusy, setMutationBusy] = useState(false);
  // What a running backup, move, restore or permanent delete is doing, named for
  // the person. mutationBusy alone also covers states where nothing runs (an
  // unconfirmed permanent-delete record keeps the buttons off); only a named,
  // running operation holds off closing the window. Cleared with mutationBusy.
  const [runningMutation, setRunningMutation] = useState<CloseBlocker | null>(null);
  // While a backup, move or restore waits for its Windows question: what Review &
  // clean says once the person has answered there (see awaitWindowsAnswer).
  const afterWindowsAnswerRef = useRef<string | null>(null);
  useEffect(() => {
    if (mutationBusy) return;
    setRunningMutation(null);
    afterWindowsAnswerRef.current = null;
  }, [mutationBusy]);
  // Latches once Stop is pressed and clears with the run. A poll already in
  // flight when Stop is pressed returns a pre-cancel snapshot, which would
  // un-press the button for one tick - and a button that springs back reads as
  // "my click did not register" precisely when it most needs to be trusted.
  const mutationStopRequestedRef = useRef(false);
  useEffect(() => {
    if (!mutationBusy) {
      mutationStopRequestedRef.current = false;
      setMutationProgress(null);
      return;
    }
    let active = true;
    const poll = async () => {
      try {
        const snapshot = await api.mutationProgressStatus();
        if (!active) return;
        setMutationProgress(
          snapshot
            ? { ...snapshot, cancelling: snapshot.cancelling || mutationStopRequestedRef.current }
            : null
        );
      } catch {
        // A poll that fails says nothing about the action itself, which reports
        // its own outcome. Staying quiet beats replacing a running backup's bar
        // with an error about the bar.
      }
    };
    void poll();
    const timer = window.setInterval(() => void poll(), 400);
    return () => {
      active = false;
      window.clearInterval(timer);
      mutationStopRequestedRef.current = false;
      setMutationProgress(null);
    };
  }, [mutationBusy]);

  const cancelMutation = useCallback(() => {
    // Reflect the request immediately: the engine only reads the flag at its
    // next file boundary, and a button that looks unpressed for ten seconds
    // reads as broken.
    mutationStopRequestedRef.current = true;
    setMutationProgress((current) => (current ? { ...current, cancelling: true } : current));
    void api.mutationCancelCurrent();
    setStatusText("Stopping after the file currently being written…");
  }, []);

  const [mutationActivity, setMutationActivity] = useState<MutationActivityLog | null>(null);
  const recoveryHistoryRequestRef = useRef(0);
  const recoveryHistoryCursorsRef = useRef<Array<number | null>>([null]);
  const [recoveryHistoryPage, setRecoveryHistoryPage] = useState(1);
  const [recoveryHistoryLoading, setRecoveryHistoryLoading] = useState(false);
  const [recoveryHistoryError, setRecoveryHistoryError] = useState<{ cause: unknown } | null>(null);
  const [mutationMessage, setMutationMessage] = useState<string | null>(null);
  // Which Free up space step ran last, whatever started it: the step buttons,
  // the moment after a backup or the command palette. Review & clean shows the
  // backup's or the move's messages inside that step.
  const [lastMutationStep, setLastMutationStep] = useState<"backup" | "move" | "delete" | null>(null);
  // Backup and move are the only actions that can hold the disk for minutes.
  // They already run on a blocking worker, so the window stays responsive - it
  // just had nothing to show. Polled, not pushed: the engines publish a snapshot
  // between files, and the poll lives exactly as long as the action does.
  const [mutationProgress, setMutationProgress] = useState<MutationProgress | null>(null);
  // A backup, move or restore asks its Windows question before anything starts.
  // Until it's answered, Review & clean says so (not "copying…"), and closing the
  // window points at that Windows window instead of asking here, under it.
  const awaitWindowsAnswer = useCallback((waiting: string, afterAnswer: string | null) => {
    afterWindowsAnswerRef.current = afterAnswer;
    setMutationMessage(waiting);
    setRunningMutation((current) => current ? { ...current, awaitingWindows: true } : current);
  }, []);
  // `showNext` is false when the call itself came back: its own outcome is shown instead.
  const windowsAnswered = useCallback((showNext = true) => {
    setRunningMutation((current) => current?.awaitingWindows ? { ...current, awaitingWindows: false } : current);
    const next = afterWindowsAnswerRef.current;
    afterWindowsAnswerRef.current = null;
    if (next && showNext) setMutationMessage(next);
  }, []);
  const windowsCallReturned = useCallback(() => windowsAnswered(false), [windowsAnswered]);
  // The engine publishes its first progress only once the Windows question was answered Yes.
  useEffect(() => {
    if (mutationProgress) windowsAnswered();
  }, [mutationProgress, windowsAnswered]);
  const [lastMutationMove, setLastMutationMove] = useState<(MutationMoveSummary & { targetNodeId: number }) | null>(null);
  // What moved to Recovery since the file tree's last scan (the tree reads it;
  // a move doesn't scan again). Cleared by any restore, which can bring the
  // moved files, and the sizes the tree shows, back.
  const [treeMoveMarks, setTreeMoveMarks] = useState<TreeMoveMarks>(EMPTY_TREE_MOVE_MARKS);
  const markTreeAfterMove = useCallback(async (plan: OperationPlan, result: MutationMoveSummary) => {
    // A stopped move puts back what it moved, so the tree's rows and sizes are right again.
    if (result.cancelled || result.moved === 0) return;
    const { target } = plan;
    const everything = result.failed === 0 && result.skipped === 0 && !result.retainedContent;
    const movedPaths = new Set(result.entries
      .filter((entry) => entry.outcome === "Moved" || entry.outcome === "Copied")
      .map((entry) => movePathKey(entry.originalPath)));
    const moved = plan.items
      .filter((item) => item.nodeId != null && (everything || movedPaths.has(movePathKey(item.path))))
      .map((item) => item.nodeId as number);
    if (target.kind === "project") {
      // The target's node id is the project's id here, never a row of its tree.
      setTreeMoveMarks((current) => addTreeMoveMarks(current, target.projectId, { wholeProject: everything, moved }));
      return;
    }
    if (everything || movedPaths.has(movePathKey(target.path))) moved.push(target.nodeId);
    // The folders above what moved (and the target itself when part of it stayed)
    // still show the size they had before the move.
    let chain: NavItem[] = [];
    try {
      chain = await api.projectNavPath(target.projectId, target.nodeId);
    } catch {
      // The moved rows are still marked; only the "was" sizes above them aren't.
    }
    const staleFolders = chain.filter((item) => item.itemKind === "directory" && !(moved.includes(target.nodeId) && item.nodeId === target.nodeId));
    setTreeMoveMarks((current) => addTreeMoveMarks(current, target.projectId, { moved, staleFolders }));
  }, []);
  const [mutationLockInspection, setMutationLockInspection] = useState<MutationLockInspection | null>(null);
  const [mutationLockLoading, setMutationLockLoading] = useState(false);
  const [mutationBackupLevel, setMutationBackupLevel] = useState<"minimal" | "standard" | "full">("standard");
  const [mutationAllowSameVolume, setMutationAllowSameVolume] = useState(false);
  // Protected content is included only after explicit disclosure because the backup may
  // contain secrets. This stage creates a content backup and then moves supported objects
  // to holding; it does not claim object-archive-v2 completeness or final disk cleanup.
  const [mutationIncludeProtected] = useState(true);
  // The verified backup that covers the CURRENT plan. A move to the recovery area is
  // only allowed once this is set: no move without a verified backup.
  const [mutationBackupId, setMutationBackupId] = useState<number | null>(null);
  // The folder currently being investigated by path (not a registered project).
  const [investigation, setInvestigation] = useState<FolderInvestigation | null>(null);
  const investigationRunRef = useRef(0);
  const [investigationBusy, setInvestigationBusy] = useState(false);
  const [scanStatuses, setScanStatuses] = useState<Record<string, ScanStatus>>({});
  const scanStatusesRef = useRef<Record<string, ScanStatus>>({});
  const scanAnnouncementSnapshotsRef = useRef<Record<string, ScanStatus>>({});
  const [scanCelebration, setScanCelebration] = useState<{ files: number; durationMs: number; nonce: number } | null>(null);
  const celebratedJobsRef = useRef<Set<string>>(new Set());
  const [startupProgress, setStartupProgress] = useState<StartupProgress>({
    active: true,
    label: "Opening your projects…",
    detail: "Getting things ready.",
    progress: 8
  });
  const [backgroundStatus, setBackgroundStatus] = useState<string | null>("Starting Code Hangar…");
  const [statusText, setStatusText] = useState("Starting Code Hangar…");
  const [hoverHelp, setHoverHelp] = useState<string | null>(null);
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);
  const [rightPaneView, setRightPaneView] = useState<RightPaneView>(INITIAL_WORKSPACE_ROUTE.rightPaneView);
  const [primaryView, setPrimaryView] = useState<PrimaryView>(INITIAL_WORKSPACE_ROUTE.primaryView);
  const [projectView, setProjectView] = useState<ProjectView>(INITIAL_WORKSPACE_ROUTE.projectView);
  const [discoverView, setDiscoverView] = useState<DiscoverView>(INITIAL_WORKSPACE_ROUTE.discoverView);
  const [settingsView, setSettingsView] = useState<SettingsView>(INITIAL_WORKSPACE_ROUTE.settingsView);
  const [viewBackStack, setViewBackStack] = useState<WorkspaceHistoryRoute[]>([]);
  const [viewForwardStack, setViewForwardStack] = useState<WorkspaceHistoryRoute[]>([]);
  const tourReplayOriginRef = useRef<{
    route: WorkspaceRoute;
    backStack: WorkspaceRoute[];
    forwardStack: WorkspaceRoute[];
    paneCollapsed: { left: boolean; right: boolean };
    /** The saved example-projects choice, kept only when the replay showed hidden examples. */
    demoPreference: boolean | null | undefined;
  } | null>(null);
  const learningTourTriggerRef = useRef<HTMLButtonElement>(null);
  const appearanceTourTriggerRef = useRef<HTMLButtonElement>(null);
  const tourReplayFocusRef = useRef<{ original: HTMLElement | null; view: SettingsView } | null>(null);
  const [paneWidths, setPaneWidths] = useState(initialPaneWidths);
  const [paneCollapsed, setPaneCollapsed] = useState(initialPaneCollapse);
  const [startupPreferences, setStartupPreferences] = useState(initialStartupPreferences);
  // The current choices for callbacks that open documents without re-creating them.
  const startupPreferencesRef = useRef(startupPreferences);
  startupPreferencesRef.current = startupPreferences;
  const [startupRouteResolved, setStartupRouteResolved] = useState(false);
  const storedStartupRouteRef = useRef<WorkspaceRoute | null>(initialStoredWorkspaceRoute());
  const [projectSidebarFocus, setProjectSidebarFocus] = useState(true);
  const [projectInspectorExpanded, setProjectInspectorExpanded] = useState(false);
  // Set when a document is opened with "Details panel: Close it"; cleared when the person
  // shows the panel again. Not saved: "As I left it" keeps only the person's own hide.
  const [detailsClosedForDocument, setDetailsClosedForDocument] = useState(false);
  const [workspaceWindowWidth, setWorkspaceWindowWidth] = useState(
    () => typeof window !== "undefined" ? window.innerWidth : 1280
  );
  const compactProjectWindow = workspaceWindowWidth <= 1080;
  const [treePaneWidth, setTreePaneWidth] = useState(initialTreePaneWidth);
  const [sidebarCollapsed, setSidebarCollapsed] = useState(initialSidebarCollapse);
  // Recent shows the 5 newest by default; right-click the header to switch to all.
  const [recentShowAll, setRecentShowAll] = useState(false);
  const [archivedCollapsed, setArchivedCollapsed] = useState(initialArchivedCollapsed);
  const [showDemoProjects, setShowDemoProjects] = useState<boolean | null>(initialDemoProjectPreference);
  // The current choice for callbacks that run once (the startup project load).
  const showDemoProjectsRef = useRef(showDemoProjects);
  showDemoProjectsRef.current = showDemoProjects;
  const [performanceMode, setPerformanceMode] = useState<PerformanceMode>(initialPerformanceMode);
  const [themeMode, setThemeMode] = useState<ThemeMode>(initialThemeMode);
  const [advancedMode, setAdvancedMode] = useState(initialAdvancedMode);
  const [showAllProjectPaths, setShowAllProjectPaths] = useState(initialShowAllProjectPaths);
  const [showTopbarNav, setShowTopbarNav] = useState(initialShowTopbarNav);
  const [sidebarScrolled, setSidebarScrolled] = useState(false);
  const [projectSort, setProjectSort] = useState<ProjectSort>(initialProjectSort);
  const [projectAppFilter, setProjectAppFilter] = useState<string>(initialProjectAppFilter);
  const [projectStatusFilter, setProjectStatusFilter] = useState<ProjectStatusFilter>(initialProjectStatusFilter);
  // The status filter the next launch starts with: the one the person last chose
  // in the sidebar (or Clear). The status bar's Show changes the list for this
  // session only, so it isn't saved.
  const savedProjectStatusFilterRef = useRef<ProjectStatusFilter>(projectStatusFilter);
  const [projectQuery, setProjectQuery] = useState("");
  const [projectListExpanded, setProjectListExpanded] = useState(false);
  const [sessionSort, setSessionSort] = useState<SessionSort>(initialSessionSort);
  const [sessionAppFilter, setSessionAppFilter] = useState<string>(initialSessionAppFilter);
  const [sessionScope, setSessionScope] = useState<SessionScope>("all");
  const [sessionQuery, setSessionQuery] = useState("");
  const [sessionGroupsExpanded, setSessionGroupsExpanded] = useState(false);
  const [appearance, setAppearance] = useState(initialAppearance);
  const [zoneShowProtectedMetadata, setZoneShowProtectedMetadata] = useState(false);
  const [zoneAllowSensitiveReveal, setZoneAllowSensitiveReveal] = useState(false);
  const [zoneRelaxNonStrongPreview, setZoneRelaxNonStrongPreview] = useState(false);
  const selectionSeq = useRef(0);
  const pendingTreeRevealRef = useRef<{ projectId: number; nodeId: number } | null>(null);
  const sessionPreviewSeq = useRef(0);
  const sessionTitleEnrichmentAttemptedRef = useRef<Set<string>>(new Set());
  const primaryViewRef = useRef(primaryView);
  const activeViewRef = useRef({ primaryView, settingsView });
  const setFoldersActionError = useCallback((message: string | null) => {
    if (message !== null && (activeViewRef.current.primaryView !== "settings" || activeViewRef.current.settingsView !== "folders")) {
      return;
    }
    setFoldersActionErrorState(message);
  }, []);
  const riskReportExportSeqRef = useRef(0);
  const documentOpenHidesSidebarRef = useRef(false);
  const filesTabHidesSidebarRef = useRef(false);
  // The node whose open hid the sidebar, so the "showed where it is" status that follows keeps the sentence.
  const sidebarHiddenByOpenNodeRef = useRef<number | null>(null);
  const previewCacheRef = useRef<Map<string, FilePreview>>(new Map());
  const documentSearchSeq = useRef(0);
  const orphanSearchSeq = useRef(0);
  const orphanAssetSearch = useRef<{ criteria: string; controller: AbortController } | null>(null);
  const duplicateSearchSeq = useRef(0);
  const fileOrphanSeq = useRef(0);
  const manualPreviewClearProjectRef = useRef<number | null>(null);
  const watcherPreviewRefreshRef = useRef<string | null>(null);
  const graphMapRef = useRef<GraphMap | null>(null);
  const graphMapExpansionRunRef = useRef(0);
  const graphMapExpansionPauseRef = useRef(false);
  const dashboardAutoLoadAttemptedRef = useRef(false);
  // While a full "Reset all" is in flight, background DB polling (the watcher)
  // must stand down: its read would otherwise contend with the reset's large
  // write transaction and, on a non-WAL/journal database, deadlock it.
  const resettingRef = useRef(false);
  const pointerTabDragRef = useRef<{ nodeId: number; startX: number; startY: number; dragging: boolean } | null>(null);
  const projectSearchInputRef = useRef<HTMLInputElement | null>(null);
  const suppressNextTabClickRef = useRef(false);
  const { startTabPointerDrag } = useTabDrag<OpenTab>({
    pointerTabDragRef,
    suppressNextTabClickRef,
    setDraggedTabNodeId,
    setTabDropTargetNodeId,
    setTabs
  });

  const invalidateShellOpenIntent = useCallback(() => {
    historyNavigationSeq.current += 1;
    const nextGeneration = shellOpenIntentGenerationRef.current + 1;
    shellOpenIntentGenerationRef.current = nextGeneration;
    const pendingChoice = shellOpenChoiceResolverRef.current;
    if (pendingChoice) {
      shellOpenChoiceResolverRef.current = null;
      setShellOpenChoice(null);
      pendingChoice.resolve("cancel");
    }
    return nextGeneration;
  }, []);

  const navigationProjects = useMemo(
    () => shellViewer ? [shellViewer.project] : projects,
    [projects, shellViewer]
  );
  const selectedProject = useMemo(
    () => navigationProjects.find((project) => project.id === selectedProjectId) ?? null,
    [navigationProjects, selectedProjectId]
  );
  const changesUnlocked = shellViewer === null
    && selectedProjectId !== null
    && unlockedChangeProjectId === selectedProjectId;
  // The files the close question names: project drafts, unsaved values and
  // Viewer changes not kept yet, and (said separately, never counted) Viewer
  // changes already kept as a draft in Code Hangar.
  const viewerCloseNames = useMemo(() => viewerCloseDraftNames(standalone.session), [standalone.session]);
  const closeDraftNames = useMemo(() => [
    ...unsavedDrafts.map((draft) => draft.displayName),
    ...valueDrafts.filter((file) => file.draftCount > 0).map((file) => file.displayName),
    ...viewerCloseNames.unkept
  ], [unsavedDrafts, valueDrafts, viewerCloseNames]);
  const nativeClose = useNativeCloseGuard({
    // Unsaved Viewer changes count too, unless they're already kept as a
    // draft (those come back when the file is opened in Viewer again).
    draftCount: unsavedDraftCount + viewerUnkeptCount,
    draftNames: closeDraftNames,
    keptDraftNames: viewerCloseNames.kept,
    currentStatus: statusText,
    // Each thing that holds off closing is named: file writes come from
    // editLifecycle, a running operation from runningMutation, and an open
    // question by its own words. An unconfirmed permanent-delete record keeps
    // mutationBusy on but runs nothing, so it never blocks closing.
    activities: runningMutation ? [runningMutation] : [],
    question: confirmRequest
      ? questionTitle(confirmRequest.message)
      : listRemovalRequest ? questionTitle(listRemovalRequest.message) : null,
    onQuestionWaiting: focusOpenQuestion,
    pendingRef: nativeClosePendingRef,
    confirmDiscard: (message) => requestConfirm(message, {
      confirmLabel: "Discard and close",
      cancelLabel: "Keep working",
      tone: "danger",
      acknowledgeLabel: "I understand these unsaved changes will be lost. My files stay as they are."
    }),
    confirmCloseAnyway: (message) => requestConfirm(message, {
      confirmLabel: "Close anyway",
      cancelLabel: "Keep waiting",
      tone: "danger",
      acknowledgeLabel: "I understand this work is interrupted. Code Hangar checks it the next time it starts.",
      // The way out that stops only what is safe to stop, instead of cutting everything short.
      extra: <button type="button" className="secondary-button compact" onClick={() => { resolveConfirm(false); openRunningTasks(); }} data-help="Keeps the window open and lists what is running, to stop what is safe to stop.">Open running tasks</button>
    }),
    onStatus: setStatusText
  });
  const blockCatalogRemovalForDrafts = useCallback((projectIds: readonly number[] | null) => {
    const count = catalogRemovalDraftCount(projectIds, getFileDraftSnapshot(), getValueDraftSnapshot());
    if (count === 0) return false;
    setStatusText(`Stopped before changing any list: ${count} unsaved change${count === 1 ? "" : "s"} would be lost. Save or discard ${count === 1 ? "it" : "them"} first; the list of unsaved changes is open now. Nothing was discarded.`);
    setDraftsVisible(true);
    return true;
  }, []);
  const mutationRestoreScopeRef = useRef<object>({});
  useLayoutEffect(() => {
    mutationRestoreScopeRef.current = {};
    return () => { mutationRestoreScopeRef.current = {}; };
  }, [primaryView, rightPaneView, selectedProjectId]);
  // A "Remove project" that waits for its move is shown in Review & clean and is
  // kept when the person looks elsewhere: it is never dropped silently. Leaving
  // Review & clean says so once. The move itself still needs a new backup there.
  const [pendingRemovalNotice, setPendingRemovalNotice] = useState<PendingProjectRemoval | null>(null);
  const [removalResult, setRemovalResult] = useState<ProjectRemovalResult | null>(null);
  const [removalFinishing, setRemovalFinishing] = useState(false);
  // Asks Review & clean to start a fresh cleanup check even when the route and
  // the target are unchanged (a Remove… hand-off resets the check it was showing).
  const [reviewCheckRequest, setReviewCheckRequest] = useState(0);
  const previousPrimaryViewRef = useRef(primaryView);
  useEffect(() => {
    const leftReview = previousPrimaryViewRef.current === "review";
    previousPrimaryViewRef.current = primaryView;
    if (primaryView !== "review") {
      const pending = pendingPostMoveUnregister.current;
      if (leftReview && pending) {
        showMoment({
          tone: "info",
          title: `Removing ${pending.project.name} is on hold`,
          detail: "It finishes after you delete or move its files in Review & clean. To stop it, press Cancel removal there."
        });
      }
    }
  }, [primaryView, showMoment]);
  useEffect(() => {
    // Changing project turns editing off again. The only exception is the project
    // editing was just turned on for from the unsaved-changes list, on the way to
    // opening its file: that is the project being switched to.
    setUnlockedChangeProjectId((current) => (current !== null && current === selectedProjectId ? current : null));
    setChangeUnlockTarget(null);
    setChangeUnlockNext(null);
    setRewriteTarget(null);
  }, [selectedProjectId]);
  useEffect(() => {
    if (!changesUnlocked && (previewMode === "edit" || previewMode === "values")) {
      setPreviewMode("source");
    }
  }, [changesUnlocked, previewMode]);
  const requestChangeAccess = useCallback((next?: ChangeUnlockNext) => {
    if (shellViewer) {
      setStatusText("Viewer is read-only. To change this file, exit Viewer and add its folder to your projects.");
      return;
    }
    if (!selectedProject) {
      setStatusText("Choose a project before turning on editing.");
      return;
    }
    if (changesUnlocked && next?.kind === "mode") {
      // Editing is already on for this project: open the mode, with no second confirmation.
      setPreviewMode(next.mode);
      return;
    }
    setChangeUnlockNext(next ?? null);
    setChangeUnlockTarget(selectedProject);
  }, [changesUnlocked, selectedProject, shellViewer]);
  const selectedProjectScanRoot = useMemo(() => {
    if (!selectedProject) return null;
    if (selectedProject.scanRootId != null) {
      return roots.find((root) => root.id === selectedProject.scanRootId) ?? null;
    }
    const selectedPath = normalizeProjectRootPath(selectedProject.path);
    return roots.find((root) => normalizeProjectRootPath(root.path) === selectedPath) ?? null;
  }, [roots, selectedProject]);
  const displayedProjects = useMemo(
    () => visibleProjects(navigationProjects, showDemoProjects),
    [navigationProjects, showDemoProjects]
  );
  const displayedDocumentHits = useMemo(() => {
    // A conversation may belong to no project; it is shown whatever the project filter.
    const visible = new Set(visibleProjectItems(documentHits, navigationProjects, showDemoProjects));
    return documentHits.filter((hit) => visible.has(hit) || hit.kind === "conversation");
  }, [documentHits, navigationProjects, showDemoProjects]);
  const effectiveSessionInventory = useMemo(
    () => shellViewer ? [] : sessionInventory.map((session) => {
      const displayName = sessionDisplayNameNeedsEnrichment(session.displayName)
        ? sessionTitleOverrides[session.path]
        : undefined;
      return displayName ? { ...session, displayName } : session;
    }),
    [sessionInventory, sessionTitleOverrides, shellViewer]
  );
  const visibleQuickResults = useMemo(
    () => composeQuickOpenResults(quickQuery, quickResults, navigationProjects, showDemoProjects),
    [navigationProjects, quickQuery, quickResults, showDemoProjects]
  );
  const quickOpenStarterResults = useMemo(
    () => starterQuickOpenResults(displayedProjects, selectedProjectId),
    [displayedProjects, selectedProjectId]
  );
  // Group projects by available AI-session linkage, not abandonment or age.
  // A freshly added manual project can have no linked session. The legacy
  // archived identifiers/storage key stay compatible, but the UI names the
  // actual evidence: no linked AI session and no current-app marker. Folder
  // mtimes are not used (OneDrive sync inflates them). Before discovery/session
  // data loads, leave projects ungrouped rather than infer missing links.
  const archivedProjectIds = useMemo(() => {
    if (!projectDiscoveryReport || sessionInventory.length === 0) return new Set<number>();
    const normalize = (value: string) => value.replace(/[\\/]+$/, "").replace(/\//g, "\\").toLowerCase();
    const projectByPath = projects.map((project) => ({ id: project.id, path: normalize(project.path) }));
    const activeIds = new Set<number>();
    for (const session of sessionInventory) {
      if (isHermesSessionKind(session.sessionKind)) continue;
      for (const id of session.linkedRegisteredProjectIds) activeIds.add(id);
      for (const linked of session.linkedProjectPaths) {
        const p = normalize(linked);
        const hit = projectByPath.find(({ path }) => p === path || p.startsWith(`${path}\\`) || path.startsWith(`${p}\\`));
        if (hit) activeIds.add(hit.id);
      }
    }
    const archived = new Set<number>();
    for (const project of projects) {
      if (isDemoProject(project)) continue;
      // The owning AI app still listing it as active (open/recent) overrides the
      // session-linkage heuristic — e.g. a project is current in Antigravity even
      // though its conversation didn't resolve to a linked session here.
      if (project.isCurrent) continue;
      if (!activeIds.has(project.id)) archived.add(project.id);
    }
    return archived;
  }, [projects, projectDiscoveryReport, sessionInventory]);
  // Latest linked-session timestamp per project — powers the "Recently active" sort.
  const projectRecency = useMemo(() => {
    const normalize = (value: string) => value.replace(/[\\/]+$/, "").replace(/\//g, "\\").toLowerCase();
    const projectByPath = projects.map((project) => ({ id: project.id, path: normalize(project.path) }));
    const latest = new Map<number, number>();
    const bump = (id: number, ms: number) => {
      const prev = latest.get(id);
      if (prev == null || ms > prev) latest.set(id, ms);
    };
    for (const session of sessionInventory) {
      const ms = session.modifiedMs;
      if (ms == null) continue;
      for (const id of session.linkedRegisteredProjectIds) bump(id, ms);
      for (const linked of session.linkedProjectPaths) {
        const p = normalize(linked);
        const hit = projectByPath.find(({ path }) => p === path || p.startsWith(`${path}\\`) || path.startsWith(`${p}\\`));
        if (hit) bump(hit.id, ms);
      }
    }
    return latest;
  }, [projects, sessionInventory]);
  // Distinct apps actually present, for the app-filter dropdowns.
  const projectAppOptions = useMemo(() => {
    const map = new Map<string, AppMeta>();
    for (const project of displayedProjects) {
      for (const meta of projectAppMetas(project)) {
        if (!map.has(meta.slug)) map.set(meta.slug, meta);
      }
    }
    return [...map.values()].sort((a, b) => a.label.localeCompare(b.label));
  }, [displayedProjects]);
  const sessionAppOptions = useMemo(() => {
    const map = new Map<string, AppMeta>();
    for (const session of sessionInventory) {
      const meta = sessionAppMeta(session);
      if (!map.has(meta.slug)) map.set(meta.slug, meta);
    }
    return [...map.values()].sort((a, b) => a.label.localeCompare(b.label));
  }, [sessionInventory]);
  // A stored app filter that no longer matches any present app degrades to "all"
  // so the list never silently empties (e.g. after a Reset).
  const effectiveProjectAppFilter = projectAppOptions.some((o) => o.slug === projectAppFilter) ? projectAppFilter : "all";
  const effectiveSessionAppFilter = sessionAppOptions.some((o) => o.slug === sessionAppFilter) ? sessionAppFilter : "all";
  const demosVisible = useMemo(() => shouldShowDemoProjects(projects, showDemoProjects), [projects, showDemoProjects]);
  const documentProjectResolution = useMemo(
    () => resolveProjectPickerInput(displayedProjects, documentProjectInput),
    [displayedProjects, documentProjectInput]
  );
  const currentDocumentProjectAvailable = selectedProjectId !== null
    && displayedProjects.some((project) => project.id === selectedProjectId);
  const documentSearchProjectId = documentScope === "current"
    ? currentDocumentProjectAvailable ? selectedProjectId : null
    : documentScope === "project" && documentProjectResolution.kind === "resolved"
      ? documentProjectResolution.project.id
      : null;
  const currentDocumentSearchCriteria = useMemo(() => documentSearchCriteriaKey({
    query: documentQuery,
    scope: documentScope,
    projectId: documentSearchProjectId,
    indexedKind: documentKind,
    pathFilter: documentPathFilter,
    nameFilter: documentNameFilter,
    limit: documentLimit,
    includeFixtureProjects: demosVisible,
    level: documentSearchLevel,
    includeGenerated: deepSearchIncludeGenerated
  }), [demosVisible, deepSearchIncludeGenerated, documentSearchLevel, documentKind, documentLimit, documentNameFilter, documentPathFilter, documentQuery, documentScope, documentSearchProjectId]);
  const currentOrphanSearchCriteria = useMemo(() => orphanSearchCriteriaKey({
    mode: orphanMode,
    scope: orphanScope,
    projectId: selectedProjectId,
    minPreset: orphanMinPreset,
    customMiB: orphanCustomMiB,
    includePartial: orphanIncludePartial,
    stalePreset: lostStalePreset,
    signals: lostSignals,
    keyword: lostKeyword,
    assetKind: orphanAssetKind,
    minConfidence: orphanMinConfidence,
    includeFixtureProjects: demosVisible
  }), [demosVisible, lostKeyword, lostSignals, lostStalePreset, orphanAssetKind, orphanCustomMiB, orphanIncludePartial, orphanMinConfidence, orphanMinPreset, orphanMode, orphanScope, selectedProjectId]);
  const currentDuplicateSearchCriteria = useMemo(() => duplicateSearchCriteriaKey({
    scope: duplicateScope,
    projectId: selectedProjectId,
    currentFileNodeId: preview?.nodeId ?? null,
    minPreset: duplicateMinPreset,
    customMiB: duplicateCustomMiB,
    fileKind: duplicateFileKind,
    limit: duplicateLimit,
    includeFixtureProjects: demosVisible
  }), [demosVisible, duplicateCustomMiB, duplicateFileKind, duplicateLimit, duplicateMinPreset, duplicateScope, preview?.nodeId, selectedProjectId]);
  const visibleDocumentSearchCriteriaRef = useRef<string | null>(null);
  useLayoutEffect(() => {
    visibleDocumentSearchCriteriaRef.current = primaryView === "discover" && discoverView === "search"
      ? currentDocumentSearchCriteria : null;
  }, [primaryView, discoverView, currentDocumentSearchCriteria]);
  const documentSearchIsCurrent = documentSearchCriteria === currentDocumentSearchCriteria;
  const orphanSearchIsCurrent = (orphanMode === "lost" ? lostSearchCriteria : assetSearchCriteria) === currentOrphanSearchCriteria;
  const duplicateSearchIsCurrent = duplicateSearchCriteria === currentDuplicateSearchCriteria;
  const realProjectCount = useMemo(() => projects.filter((project) => !isDemoProject(project)).length, [projects]);
  const tourHasRealProjects = realProjectCount > 0;
  // True only in the connector edition (built with agent_automation). The base/local
  // edition links none of the connector commands, so its AI panels would be dead UI.
  const connectorBuild = connectorFrontendBuild
    && shellViewer === null
    && (security?.activeFeatures.includes("agent_automation") ?? false);
  const displayedProjectIds = useMemo(() => new Set(displayedProjects.map((project) => project.id)), [displayedProjects]);
  const displayedPinnedItems = useMemo(
    () => pinnedItems.filter((item) => {
      if (shellViewer) return item.projectId != null && displayedProjectIds.has(item.projectId);
      if (item.itemKind === "project") return displayedProjectIds.has(item.nodeId);
      if (item.projectId != null) return displayedProjectIds.has(item.projectId);
      return true;
    }),
    [displayedProjectIds, pinnedItems, shellViewer]
  );
  const displayedRecentItems = useMemo(
    () => shellViewer
      ? recentItems.filter((item) => item.projectId != null && displayedProjectIds.has(item.projectId))
      : recentItems,
    [displayedProjectIds, recentItems, shellViewer]
  );
  const previewPolicy = useMemo<PreviewPolicy>(
    () => ({
      allowSensitiveReveal: zoneAllowSensitiveReveal,
      relaxNonStrongProtectedPreview: zoneRelaxNonStrongPreview
    }),
    [zoneAllowSensitiveReveal, zoneRelaxNonStrongPreview]
  );

  const selectedPinned = useMemo(
    () => preview
      ? pinnedItems.some((item) => (
          item.nodeId === preview.nodeId
          && item.projectId === preview.projectId
          && item.itemKind === "file"
        ))
      : false,
    [pinnedItems, preview]
  );
  const selectedFootprint = useMemo(
    () => dashboard?.largestProjects.find((project) => project.projectId === selectedProjectId) ?? null,
    [dashboard, selectedProjectId]
  );
  const reviewTargetNodeId = planTargetNode?.nodeId ?? selectedProjectId ?? null;
  useLayoutEffect(() => {
    // Operation history remains in Recovery; a new review must not inherit the
    // previous target's transient backup/move/restore message.
    setMutationMessage(null);
  }, [reviewTargetNodeId]);
  const activeOperationPlan = useMemo(() => {
    if (!operationPlan || reviewTargetNodeId === null) {
      return null;
    }
    return operationPlan.target.nodeId === reviewTargetNodeId ? operationPlan : null;
  }, [operationPlan, reviewTargetNodeId]);
  const activeRiskReport = useMemo(() => {
    if (!activeOperationPlan || !riskReport) {
      return null;
    }
    return riskReport.target.nodeId === activeOperationPlan.target.nodeId ? riskReport : null;
  }, [activeOperationPlan, riskReport]);
  const mutationReviewScopeRef = useRef<object | null>(null);
  const mutationReviewScopeKey = activeOperationPlan && primaryView === "review"
    ? JSON.stringify([activeOperationPlan.target.nodeId, activeOperationPlan.targetFingerprint, mutationIncludeProtected])
    : null;
  useLayoutEffect(() => {
    // A committed target/route change invalidates in-flight backup acceptance,
    // including A -> B -> A navigation that happens to return to the same fingerprint.
    mutationReviewScopeRef.current = mutationReviewScopeKey ? {} : null;
    setMutationBackupId(null);
  }, [mutationReviewScopeKey]);
  const selectedProjectOverlapWarning = useMemo(
    () => selectedProject ? projectOverlapWarning(selectedProject, displayedProjects) : null,
    [displayedProjects, selectedProject]
  );
  const previewOrphanStatus = preview ? orphanStatusByMembership[fileMembershipKey(preview.projectId, preview.nodeId)] ?? null : null;
  const rootTreeItems = useMemo(() => treePages.root?.items ?? [], [treePages.root]);
  const selectedProjectSessions = useMemo(() => {
    if (!selectedProject) return [];
    // Same source and matcher as the sidebar's per-project session groups, so the
    // project's Sessions tab can never disagree with the sidebar (a projects-only
    // rescan replaces the report but not the inventory). The last discovery report
    // is only a fallback for before any session inventory has loaded.
    const source = effectiveSessionInventory.length > 0 ? effectiveSessionInventory : projectDiscoveryReport?.sessions ?? [];
    const projectById = new Map(projects.map((project) => [project.id, project]));
    const projectByPath = projects.map((project) => ({ project, path: normalizeProjectPath(project.path) }));
    return source.filter((session) =>
      !isHermesSessionKind(session.sessionKind)
      && findSessionProject(session, projectById, projectByPath)?.id === selectedProject.id
    );
  }, [effectiveSessionInventory, projectDiscoveryReport, projects, selectedProject]);
  // The registered project the open session belongs to (same matcher again) —
  // drives the session pane's Back target and its "Open project" action.
  const previewSessionProject = useMemo(() => {
    if (!previewSession) return null;
    const projectById = new Map(projects.map((project) => [project.id, project]));
    const projectByPath = projects.map((project) => ({ project, path: normalizeProjectPath(project.path) }));
    return findSessionProject(previewSession, projectById, projectByPath) ?? null;
  }, [previewSession, projects]);
  // Left-sidebar Sessions, organised the way the user expects: sessions that
  // belong to a registered project grouped under that project, then independent
  // sessions (no project), then Hermes (high-volume — kept separate). Built only
  // from the session inventory, so project discovery never changes it.
  const sidebarSessionGroups = useMemo(() => {
    const projectById = new Map(projects.map((project) => [project.id, project]));
    const projectByPath = projects.map((project) => ({ project, path: normalizeProjectPath(project.path) }));
    const byProject = new Map<number, { project: ProjectSummary; sessions: SessionDiscoveryCandidate[] }>();
    const independent: SessionDiscoveryCandidate[] = [];
    const hermes: SessionDiscoveryCandidate[] = [];
    for (const session of effectiveSessionInventory) {
      if (isHermesSessionKind(session.sessionKind)) {
        hermes.push(session);
        continue;
      }
      const project = findSessionProject(session, projectById, projectByPath);
      if (project) {
        const group = byProject.get(project.id) ?? { project, sessions: [] };
        group.sessions.push(session);
        byProject.set(project.id, group);
      } else {
        independent.push(session);
      }
    }
    const projectGroups = [...byProject.values()].sort((a, b) => a.project.name.localeCompare(b.project.name));
    return { projectGroups, independent, hermes };
  }, [effectiveSessionInventory, projects]);
  const reviewProjectGroups = useMemo(
    () => sidebarSessionGroups.projectGroups.filter(({ project }) => realProjectCount === 0 || !isDemoProject(project)),
    [realProjectCount, sidebarSessionGroups.projectGroups]
  );
  // Apply the session sort + app filter to the grouped sessions for rendering.
  const displayedSessionGroups = useMemo(() => {
    return displayedSidebarSessionGroups(sidebarSessionGroups, {
      sort: sessionSort,
      appFilter: effectiveSessionAppFilter,
      query: sessionQuery,
      scope: sessionScope
    });
  }, [sidebarSessionGroups, sessionSort, effectiveSessionAppFilter, sessionQuery, sessionScope]);
  const sessionContentFiltersActive = sessionQuery.trim().length > 0 || effectiveSessionAppFilter !== "all";
  const sessionListFiltersActive = sessionContentFiltersActive || sessionScope !== "all";
  const sessionListCountLabel = sessionCountLabel(displayedSessionGroups.count, sessionInventory.length, sessionListFiltersActive, sessionInventoryState, sessionListMayMiss);
  const sessionSearchActive = sessionQuery.trim().length > 0;
  const renderedSessionGroups = useMemo(() => {
    if (sessionContentFiltersActive || sessionGroupsExpanded) {
      return { ...displayedSessionGroups, hiddenGroupCount: 0, compacted: false };
    }
    return compactSidebarSessionGroups(displayedSessionGroups, SESSION_GROUP_PREVIEW_LIMIT);
  }, [displayedSessionGroups, sessionContentFiltersActive, sessionGroupsExpanded]);
  const clearSessionListFilters = useCallback(() => {
    setSessionQuery("");
    setSessionAppFilter("all");
    setSessionScope("all");
  }, []);
  useEffect(() => {
    if (sessionInventory.length === 0) {
      sessionTitleEnrichmentAttemptedRef.current.clear();
      setSessionTitleOverrides((current) => Object.keys(current).length === 0 ? current : {});
      return;
    }
    const attempted = sessionTitleEnrichmentAttemptedRef.current;
    const selectedSessionPaths = new Set(selectedProjectSessions.map((session) => session.path));
    const candidates = sessionInventory
      .filter((session) => !sessionTitleOverrides[session.path] && sessionDisplayNameNeedsEnrichment(session.displayName) && !attempted.has(session.path))
      .sort((left, right) => {
        const leftSelected = selectedSessionPaths.has(left.path);
        const rightSelected = selectedSessionPaths.has(right.path);
        return Number(rightSelected) - Number(leftSelected);
      })
      .slice(0, 8);
    if (candidates.length === 0) return;
    candidates.forEach((session) => attempted.add(session.path));
    void Promise.all(candidates.map(async (session) => {
      try {
        const preview = await api.sessionPreview(session.path, false);
        const displayName = enrichedSessionDisplayName(session.displayName, preview.text);
        return displayName === session.displayName ? null : ([session.path, displayName] as const);
      } catch {
        return null;
      }
    })).then((updates) => {
      const titlesByPath = new Map(updates.filter((update): update is readonly [string, string] => update !== null));
      if (titlesByPath.size === 0) return;
      setSessionTitleOverrides((current) => {
        const next = { ...current };
        for (const [path, displayName] of titlesByPath) next[path] = displayName;
        return next;
      });
    });
  }, [selectedProjectSessions, sessionInventory, sessionTitleOverrides]);
  const selectedFootprintForView = useMemo(
    () => selectedFootprint ?? deriveFootprintFromRootItems(selectedProject, rootTreeItems),
    [rootTreeItems, selectedFootprint, selectedProject]
  );
  const scanStatusList = useMemo(() => Object.values(scanStatuses), [scanStatuses]);
  const runningScanStatuses = useMemo(
    () => scanStatusList.filter((status) => ["running", "cancelling"].includes(status.state)),
    [scanStatusList]
  );
  const primaryRunningScan = runningScanStatuses[0] ?? null;
  const primaryRunningScanProgress = useMemo(
    () => (primaryRunningScan ? scanProgressParts(primaryRunningScan) : null),
    [primaryRunningScan]
  );
  // The status bar names what is being scanned instead of a job or root id.
  const primaryRunningScanTarget = useMemo(
    () => (primaryRunningScan ? scanTargetName(primaryRunningScan, projects) : null),
    [primaryRunningScan, projects]
  );
  const latestScanStatus = scanStatusList.at(-1) ?? null;
  const runningJobKey = runningScanStatuses.map((status) => status.jobId).sort().join("|");
  // A short count that fits next to its Show button, never cut off.
  const staleProjectsStatusText = watcherStatus && watcherStatus.staleProjects > 0
    ? `${watcherStatus.staleProjects} project folder${watcherStatus.staleProjects === 1 ? "" : "s"} out of date`
    : null;
  const backgroundStatusText = useMemo(() => {
    if (backgroundStatus) return backgroundStatus;
    if (
      watcherStatus?.focused?.state === "dirty"
      && focusedFileStatusIsRelevant(primaryView, projectView, previewSession !== null)
    ) return watcherStatus.focused.message;
    if (staleProjectsStatusText) return staleProjectsStatusText;
    return null;
  }, [backgroundStatus, previewSession, primaryView, projectView, staleProjectsStatusText, watcherStatus]);
  // The out-of-date warning in the status bar carries a Show button that lists
  // just those projects in the sidebar. It appears only while that warning is
  // what the bar shows, and not in Viewer, where the sidebar is not in use.
  const outOfDateStatusShown = backgroundStatusText !== null
    && staleProjectsStatusText !== null
    && backgroundStatusText === staleProjectsStatusText
    && shellViewer === null
    && standalone.session === null;
  const rootIsScanning = useCallback(
    (rootId: number) => runningScanStatuses.some((status) => status.rootIds.includes(rootId)),
    [runningScanStatuses]
  );
  // File links says "being scanned now" for these folders instead of offering Re-scan.
  const scanningRootIds = useMemo(
    () => runningScanStatuses.flatMap((status) => status.rootIds),
    [runningScanStatuses]
  );
  const watcherProjectsByProjectId = useMemo(() => {
    const map = new Map<number, WatcherStatus["projects"][number]>();
    for (const status of watcherStatus?.projects ?? []) {
      if (typeof status.projectId === "number") map.set(status.projectId, status);
    }
    return map;
  }, [watcherStatus]);
  const watcherProjectsByRootId = useMemo(() => {
    const map = new Map<number, WatcherStatus["projects"][number]>();
    for (const status of watcherStatus?.projects ?? []) {
      map.set(status.scanRootId, status);
    }
    return map;
  }, [watcherStatus]);
  const projectWatchStatus = useCallback(
    (project: ProjectSummary) => {
      const byProject = watcherProjectsByProjectId.get(project.id);
      if (byProject) return byProject;
      const rootId = project.scanRootId ?? roots.find((root) => root.path === project.path)?.id ?? null;
      return rootId === null ? null : watcherProjectsByRootId.get(rootId) ?? null;
    },
    [roots, watcherProjectsByProjectId, watcherProjectsByRootId]
  );
  const projectScanState = useCallback(
    (project: ProjectSummary): ProjectScanState => {
      const rootId = project.scanRootId ?? roots.find((root) => root.path === project.path)?.id ?? null;
      const watchState = projectWatchStatus(project)?.state;
      return resolveProjectScanState(
        project.scanState,
        watchState,
        rootId !== null && rootIsScanning(rootId),
        projectsFromCache && project.source === "scan" && project.scanState === "scanned"
      );
    },
    [projectWatchStatus, projectsFromCache, rootIsScanning, roots]
  );
  // Coarse status bucket for the project status filter: ready | scanning | needs-scan.
  const projectStatusBucket = useCallback(
    (project: ProjectSummary): Exclude<ProjectStatusFilter, "all"> => {
      const state = projectScanState(project);
      if (state === "scanning") return "scanning";
      if (state === "outdated") return "needs-scan";
      return "ready";
    },
    [projectScanState]
  );
  const orderedDisplayedProjects = useMemo(() => {
    return orderSidebarProjects(displayedProjects, {
      sort: projectSort,
      appFilter: effectiveProjectAppFilter,
      statusFilter: projectStatusFilter,
      query: projectQuery,
      archivedProjectIds,
      recencyByProjectId: projectRecency,
      getStatusBucket: projectStatusBucket
    });
  }, [displayedProjects, archivedProjectIds, projectSort, effectiveProjectAppFilter, projectStatusFilter, projectQuery, projectRecency, projectStatusBucket]);
  const projectListFiltersActive = projectQuery.trim().length > 0 || effectiveProjectAppFilter !== "all" || projectStatusFilter !== "all";
  const projectListCountLabel = projectListFiltersActive
    ? `${orderedDisplayedProjects.all.length}/${displayedProjects.length}`
    : String(orderedDisplayedProjects.all.length);
  const projectListHasOverflow = !projectListFiltersActive && orderedDisplayedProjects.all.length > PROJECT_LIST_PREVIEW_LIMIT;
  const displayedSidebarProjects = useMemo(() => {
    if (!projectListHasOverflow || projectListExpanded) {
      return { projects: orderedDisplayedProjects.all, hiddenCount: 0, compacted: false };
    }
    return compactSidebarProjects(orderedDisplayedProjects.all, {
      limit: PROJECT_LIST_PREVIEW_LIMIT,
      selectedProjectId
    });
  }, [orderedDisplayedProjects.all, projectListExpanded, projectListHasOverflow, selectedProjectId]);
  const firstRenderedArchivedProjectId = displayedSidebarProjects.projects.find((project) => archivedProjectIds.has(project.id))?.id ?? null;
  const clearProjectListFilters = useCallback(() => {
    setProjectQuery("");
    setProjectAppFilter("all");
    savedProjectStatusFilterRef.current = "all";
    setProjectStatusFilter("all");
  }, []);
  // Show in the status bar: open the sidebar's project list filtered to the
  // projects that are out of date or missing. Clear in the sidebar undoes it.
  const showOutOfDateProjects = useCallback(() => {
    setProjectSidebarFocus(false);
    setPaneCollapsed((current) => ({ ...current, left: false }));
    setSidebarCollapsed((current) => ({ ...current, projects: false }));
    setProjectQuery("");
    setProjectAppFilter("all");
    setProjectStatusFilter("needs-scan");
    setStatusText("Showing out-of-date or missing projects.");
  }, []);
  // Live status + per-project state for the Deep Scan "building inventory" panel.
  const buildScanStatus = deepScanProgress?.scanJobId
    ? scanStatuses[deepScanProgress.scanJobId] ?? null
    : null;
  const buildProjects = useMemo<BuildProject[]>(() => {
    if (!buildScanStatus) return [];
    // The scan walks roots sequentially in rootPaths order, so the project that
    // contains currentPath is being visited now. Earlier roots are only labelled
    // "processed" until the whole job completes; a later failure must never make
    // them look like a proven, ready inventory.
    const normalize = (value: string) => value.replace(/[\\/]+$/, "").replace(/\//g, "\\").toLowerCase();
    const order = buildScanStatus.rootPaths.map(normalize);
    const current = buildScanStatus.currentPath ? normalize(buildScanStatus.currentPath) : null;
    let currentIndex = -1;
    if (current) {
      currentIndex = order.findIndex((path) => current === path || current.startsWith(`${path}\\`));
    }
    const terminal = deepScanOutcomeFromScanState(buildScanStatus.state) != null;
    // The scan is actively working even when currentPath can't be pinned to a root
    // (the estimate/persist/finalize phases). In that case show the not-yet-done
    // projects as "indexing", not "queued", so the panel never looks stuck.
    const working = !terminal && buildScanStatus.scannedFiles > 0;
    return projectsInScan(buildScanStatus, projects)
      .map((project) => ({ project, index: order.indexOf(normalize(project.path)) }))
      .sort((a, b) => (a.index < 0 ? order.length : a.index) - (b.index < 0 ? order.length : b.index))
      .map(({ project, index }) => {
        const state = deepScanBuildProjectState(buildScanStatus.state, index, currentIndex, working);
        return {
          id: project.id,
          name: project.name,
          state,
          done: state === "indexed",
          current: state === "indexing"
        };
      });
  }, [buildScanStatus, projects]);
  const buildDoneRef = useRef(false);
  useEffect(() => {
    if (deepScanProgress?.phase !== "building") {
      buildDoneRef.current = false;
      return;
    }
    if (!buildScanStatus || ["running", "cancelling", "queued"].includes(buildScanStatus.state)) return;
    if (buildDoneRef.current) return;
    buildDoneRef.current = true;
    const outcome = deepScanOutcomeFromScanState(buildScanStatus.state);
    if (!outcome) return;
    const scannedFiles = buildScanStatus.scannedFiles.toLocaleString();
    const note = outcome === "completed"
      ? `Scanned ${deepScanProgress.addedCount} project${deepScanProgress.addedCount === 1 ? "" : "s"}. Their files and project docs are ready.`
      : outcome === "partial"
        ? `Scanned at least ${scannedFiles} files, but not every folder. What was scanned is kept; resume to finish.`
        : outcome === "cancelled"
          ? `You stopped the scan after ${scannedFiles} files. What was already scanned is kept.`
          : `The scan stopped after ${scannedFiles} files: ${presentBackendMessage(buildScanStatus.error ?? buildScanStatus.message).reason}.`;
    setDeepScanProgress((current) =>
      current && current.phase === "building"
        ? {
            ...current,
            phase: "done",
            outcome,
            retryRootIds: buildScanStatus.rootIds,
            note
          }
        : current
    );
    // The panel never closes by itself. If it was hidden, say it ended and
    // offer the way back to its summary.
    if (!deepScanOverlayVisibleRef.current) {
      showMoment({
        tone: outcome === "completed" ? "success" : "attention",
        title: deepScanTerminalPresentation("done", outcome).title ?? "Find all my projects ended",
        detail: note,
        action: { label: "See results", run: () => setDeepScanOverlayVisible(true) }
      });
    }
  }, [deepScanProgress?.addedCount, deepScanProgress?.phase, buildScanStatus, showMoment]);
  useEffect(() => {
    deepScanOverlayVisibleRef.current = deepScanOverlayVisible;
  }, [deepScanOverlayVisible]);
  const projectRootPath = useCallback(
    (project: ProjectSummary) =>
      (project.scanRootId != null
        ? roots.find((root) => root.id === project.scanRootId)?.path
        : roots.find((root) => root.path === project.path)?.path) ?? project.path,
    [roots]
  );
  const isProjectLayout = primaryView === "project" || primaryView === "review";
  const reviewFocusedLayout = primaryView === "review";
  // A spotlight tour must keep its navigation targets visible. This is a
  // temporary layout override, not a change to the user's pane preferences.
  const leftPaneCollapsedForLayout = !tourActive && projectSidebarCollapsedForLayout(
    primaryView,
    projectView,
    paneCollapsed.left,
    projectSidebarFocus,
    compactProjectWindow,
    startupPreferences.documentSidebar
  );
  // Read by the paths that open a document, so the status bar can say that the open hid the sidebar.
  const documentOpenHidesSidebarNow = documentOpenHidesSidebar(
    leftPaneCollapsedForLayout,
    tourActive,
    paneCollapsed.left,
    projectSidebarFocus,
    compactProjectWindow,
    startupPreferences.documentSidebar
  );
  useEffect(() => {
    documentOpenHidesSidebarRef.current = documentOpenHidesSidebarNow;
  }, [documentOpenHidesSidebarNow]);
  // The Files tab hides the sidebar too, and it turns the project focus back on first,
  // so a sidebar the person had brought back hides again: asked with the focus on.
  const filesTabHidesSidebarNow = documentOpenHidesSidebar(
    leftPaneCollapsedForLayout,
    tourActive,
    paneCollapsed.left,
    true,
    compactProjectWindow,
    startupPreferences.documentSidebar
  );
  useEffect(() => {
    filesTabHidesSidebarRef.current = filesTabHidesSidebarNow;
  }, [filesTabHidesSidebarNow]);
  useEffect(() => {
    if (!leftPaneCollapsedForLayout) sidebarHiddenByOpenNodeRef.current = null;
  }, [leftPaneCollapsedForLayout]);
  const inspectorLayoutCompact = compactProjectWindow || workspaceCenterPaneIsCramped(
    workspaceWindowWidth,
    leftPaneCollapsedForLayout ? COLLAPSED_PANE_WIDTH : paneWidths.left,
    paneCollapsed.right ? COLLAPSED_PANE_WIDTH : paneWidths.right
  );
  const projectInspectorAutoCollapse = primaryView === "project"
    && projectInspectorAutoCollapses(projectView, inspectorLayoutCompact);
  const rightPaneCollapsedForLayout = projectInspectorCollapsedForLayout(
    primaryView,
    projectView,
    paneCollapsed.right,
    projectInspectorExpanded,
    inspectorLayoutCompact,
    detailsClosedForDocument
  );
  // "Close it" closed Details for a document; choosing "Leave it as it is" gives the panel back.
  useEffect(() => {
    if (startupPreferences.documentDetails === "keep") setDetailsClosedForDocument(false);
  }, [startupPreferences.documentDetails]);
  const aiExplainHostedInInspector = projectInspectorHostsAiExplain(
    isProjectLayout,
    rightPaneView,
    rightPaneCollapsedForLayout,
    aiExplainDocked
  );
  const projectViewHasFileInspector = primaryView !== "project" || projectViewUsesFileInspector(projectView);
  const inspectorPreview = projectViewHasFileInspector ? preview : null;
  const inspectorFolderExplanation = projectViewHasFileInspector ? folderExplanation : null;
  const inspectorContext = projectViewHasFileInspector
    ? FILE_INSPECTOR_CONTEXT
    : projectInspectorContext(projectView, selectedProject?.name, selectedProjectSessions.length);
  const detailsPaneSubject = previewSession?.displayName
    ?? (projectViewHasFileInspector
      ? preview?.displayName ?? folderExplanation?.displayName ?? FILE_INSPECTOR_CONTEXT.subject
      : inspectorContext.subject);
  const workspaceStyle = useMemo(
    () => ({
      "--left-pane-width": `${leftPaneCollapsedForLayout ? COLLAPSED_PANE_WIDTH : paneWidths.left}px`,
      "--right-pane-width": `${rightPaneCollapsedForLayout ? COLLAPSED_PANE_WIDTH : paneWidths.right}px`
    }) as CSSProperties,
    [leftPaneCollapsedForLayout, paneWidths.left, paneWidths.right, rightPaneCollapsedForLayout]
  );
  // Width the edge-docked "Explain this" card reserves on the right in tool views:
  // a small card (≈ the floating window) when open, a thin strip when collapsed.
  // Set on the app shell so both the card and the content-reflow reserve read it.
  const appShellStyle = useMemo(
    () => ({ "--ai-edge-width": `${aiExplainCollapsed ? 44 : 360}px` }) as CSSProperties,
    [aiExplainCollapsed]
  );
  // A freshly opened Explain target shows expanded (never inherit a stale strip).
  useEffect(() => {
    if (aiExplainTarget) setAiExplainCollapsed(false);
  }, [aiExplainTarget]);
  useEffect(() => {
    if (!import.meta.env.DEV || !connectorBuild || acceptanceAiPanelOpened.current) return;
    if (new URLSearchParams(window.location.search).get("acceptanceAiPanel") !== "file") return;
    if (preview?.state !== "ready" || preview.nodeId <= 0) return;
    acceptanceAiPanelOpened.current = true;
    openExplain({ kind: "file", nodeId: preview.nodeId, path: preview.path });
  }, [connectorBuild, openExplain, preview]);
  useEffect(() => {
    setProjectInspectorExpanded(false);
  }, [inspectorLayoutCompact, projectView, selectedProjectId]);
  useEffect(() => {
    const updateWindowWidth = () => setWorkspaceWindowWidth(window.innerWidth);
    window.addEventListener("resize", updateWindowWidth);
    return () => window.removeEventListener("resize", updateWindowWidth);
  }, []);
  const contentGridStyle = useMemo(
    () => ({ "--tree-pane-width": `${treePaneWidth}px` }) as CSSProperties,
    [treePaneWidth]
  );

  const setScanStatus = useCallback((status: ScanStatus) => {
    const next = mergeScanStatusSnapshot(scanStatusesRef.current, status);
    if (next === scanStatusesRef.current) return;
    scanStatusesRef.current = next;
    setScanStatuses(next);
  }, []);

  // A restore that puts a project back on the list starts the normal scan for it, as
  // adding a folder does, so it doesn't sit at "Not scanned yet" until a manual re-scan.
  const scanRestoredProject = useCallback((rootIds: number[]) => scanRestoredProjects(rootIds, {
    isScanning: rootIsScanning,
    startScan: async (ids) => {
      const jobId = await api.scanStart(ids, performanceMode);
      setScanStatus(await api.scanStatus(jobId));
    }
  }), [performanceMode, rootIsScanning, setScanStatus]);

  useEffect(() => {
    window.localStorage.removeItem(DEPRECATED_PROJECT_CACHE_STORAGE_KEY);
  }, []);

  useEffect(() => {
    window.localStorage.setItem(PANE_WIDTH_STORAGE_KEY, JSON.stringify(paneWidths));
  }, [paneWidths]);

  useEffect(() => {
    // Replay opens the sidebar temporarily. A quit mid-tour must keep the user's layout.
    if (tourReplayOriginRef.current) return;
    window.localStorage.setItem(PANE_COLLAPSE_STORAGE_KEY, JSON.stringify(paneCollapsed));
  }, [paneCollapsed]);

  useEffect(() => {
    window.localStorage.setItem(STARTUP_PREFERENCES_STORAGE_KEY, JSON.stringify(startupPreferences));
  }, [startupPreferences]);

  useEffect(() => {
    window.localStorage.setItem(TREE_WIDTH_STORAGE_KEY, String(treePaneWidth));
  }, [treePaneWidth]);

  useEffect(() => {
    window.localStorage.setItem(SIDEBAR_COLLAPSE_STORAGE_KEY, JSON.stringify(sidebarCollapsed));
  }, [sidebarCollapsed]);

  useEffect(() => {
    window.localStorage.setItem(ARCHIVED_COLLAPSE_STORAGE_KEY, String(archivedCollapsed));
  }, [archivedCollapsed]);

  const rememberedFoldersAskedRef = useRef(false);
  useEffect(() => {
    if (!inventoryReady || rememberedFoldersAskedRef.current) return;
    rememberedFoldersAskedRef.current = true;
    void loadRememberedFolders({ read: api.readRememberedFolders, save: api.saveRememberedFolders }, window.localStorage);
  }, [inventoryReady]);

  const lostPresetsLoadedRef = useRef(false);
  const persistLostPresets = useMemo(
    () => createLostPresetSaveQueue((presetsJson) => api.saveLostProjectPresets(presetsJson)),
    []
  );
  useEffect(() => {
    if (!inventoryReady || lostPresetsLoadedRef.current) return;
    lostPresetsLoadedRef.current = true;
    let cancelled = false;
    const loadGeneration = lostPresetSaveGenerationRef.current;
    const legacyState = readLegacyLostPresetState(window.localStorage);
    const legacy = legacyState.presets;
    if (legacyState.present && legacy.length === 0) {
      // Invalid or already-empty legacy plaintext has no usable state to migrate.
      // Remove it immediately so a client/path fragment cannot persist forever.
      clearLegacyLostPresets(window.localStorage);
    }
    void api.readLostProjectPresets().then(async (stored) => {
      let merged = mergeLostPresets(parseLostPresets(stored), legacy);
      if (lostPresetSaveGenerationRef.current !== loadGeneration) {
        // A person saved while the startup read was in flight. Their newer
        // in-memory snapshot wins, while still retaining distinct older names.
        merged = mergeLostPresets(savedLostPresetsRef.current, merged);
      }
      if (!cancelled) {
        savedLostPresetsRef.current = merged;
        setSavedLostPresets(merged);
        setLostPresetsReady(true);
      }
      if (legacy.length > 0) {
        // Erase the former plaintext copy only after the encrypted catalog has
        // accepted the complete merged record. A failed migration keeps the
        // old copy so an upgrade cannot silently lose the person's presets.
        try {
          await persistLostPresets(JSON.stringify(merged));
          clearLegacyLostPresets(window.localStorage);
        } catch {
          if (!cancelled) {
            setStatusText("Saved filters stay available until Code Hangar closes, but Code Hangar couldn't move them into its encrypted project list yet.");
          }
        }
      }
    }).catch(() => {
      if (!cancelled) {
        if (legacy.length > 0 && lostPresetSaveGenerationRef.current === loadGeneration) {
          savedLostPresetsRef.current = legacy;
          setSavedLostPresets(legacy);
        }
        // Do not enable writes when the existing encrypted catalog could not be
        // read. Replacing an unknown catalog with a new single preset would
        // silently discard prior filters.
        setStatusText("Code Hangar couldn't read the encrypted saved filters. Saving is paused to protect the existing list; reopen the app to retry.");
      }
    });
    return () => { cancelled = true; };
  }, [inventoryReady, persistLostPresets]);

  // The probe runs off the window thread, so two overlapping probes (start, then
  // opening Add projects) can answer out of order. Only the latest one is shown.
  const refreshInstalledApps = useCallback(async () => {
    const sequence = installedAppsSequenceRef.current + 1;
    installedAppsSequenceRef.current = sequence;
    setInstalledAppsLoading(true);
    setInstalledAppsError(null);
    try {
      const apps = await api.detectInstalledApps();
      if (sequence !== installedAppsSequenceRef.current) return;
      setInstalledApps(apps);
    } catch (error) {
      if (sequence !== installedAppsSequenceRef.current) return;
      setInstalledAppsError(error instanceof Error ? error.message : String(error));
    } finally {
      if (sequence === installedAppsSequenceRef.current) setInstalledAppsLoading(false);
    }
  }, []);

  const refreshWslScanPreference = useCallback(async () => {
    const sequence = wslPreferenceSequenceRef.current + 1;
    wslPreferenceSequenceRef.current = sequence;
    setWslPreferencePending(true);
    setWslPreferenceError(null);
    try {
      const enabled = await api.wslScanEnabled();
      if (sequence !== wslPreferenceSequenceRef.current) return;
      wslConfirmedChoiceRef.current = enabled;
      wslRequestedChoiceRef.current = enabled;
      setWslScanChoice(enabled);
    } catch (error) {
      if (sequence !== wslPreferenceSequenceRef.current) return;
      wslRequestedChoiceRef.current = wslConfirmedChoiceRef.current;
      setWslScanChoice(wslConfirmedChoiceRef.current);
      setWslPreferenceError(backendErrorLine(error, "read your saved WSL choice"));
    } finally {
      if (sequence === wslPreferenceSequenceRef.current) setWslPreferencePending(false);
    }
  }, []);

  const updateWslScanPreference = useCallback((enabled: boolean) => {
    const sequence = wslPreferenceSequenceRef.current + 1;
    wslPreferenceSequenceRef.current = sequence;
    // Record intent synchronously so even an immediate programmatic scan uses
    // the latest click, while the checkbox itself stays on the confirmed value.
    wslRequestedChoiceRef.current = enabled;
    setWslPreferencePending(true);
    setWslPreferenceError(null);
    const operation = applyWslScanPreference(enabled, {
      setEnabled: api.setWslScanEnabled,
      readEnabled: api.wslScanEnabled
    });
    wslPreferenceApplyRef.current = operation;
    void operation
      .then((appliedEnabled) => {
        if (sequence !== wslPreferenceSequenceRef.current) return;
        wslConfirmedChoiceRef.current = appliedEnabled;
        wslRequestedChoiceRef.current = appliedEnabled;
        setWslScanChoice(appliedEnabled);
      })
      .catch((error) => {
        if (sequence !== wslPreferenceSequenceRef.current) return;
        wslRequestedChoiceRef.current = wslConfirmedChoiceRef.current;
        setWslScanChoice(wslConfirmedChoiceRef.current);
        setWslPreferenceError(backendErrorLine(error, "change your WSL choice"));
      })
      .finally(() => {
        if (wslPreferenceApplyRef.current === operation) wslPreferenceApplyRef.current = null;
        if (sequence === wslPreferenceSequenceRef.current) setWslPreferencePending(false);
      });
  }, []);

  const startWslGatedProjectDiscovery = useCallback(async <T,>(
    scope: WslGatedDiscoveryScope,
    start: (appliedEnabled: boolean) => Promise<T>
  ) => {
    const pendingPreference = wslPreferenceApplyRef.current;
    const sequence = wslPreferenceSequenceRef.current + 1;
    wslPreferenceSequenceRef.current = sequence;
    setWslPreferencePending(true);
    setWslPreferenceError(null);
    const requestedEnabled = wslRequestedChoiceRef.current;
    try {
      // A scan triggered immediately after a toggle observes that exact toggle.
      // If its persistence failed, this scan aborts instead of silently retrying
      // with an ambiguous scope.
      if (pendingPreference) await pendingPreference;
      const gated = await runWslGatedDiscovery({
        scope,
        requestedEnabled,
        port: {
          setEnabled: api.setWslScanEnabled,
          readEnabled: api.wslScanEnabled
        },
        start
      });
      wslConfirmedChoiceRef.current = gated.appliedEnabled;
      wslRequestedChoiceRef.current = gated.appliedEnabled;
      setWslScanChoice(gated.appliedEnabled);
      return gated.result;
    } catch (error) {
      if (isWslScanPreferenceApplyError(error)) {
        wslRequestedChoiceRef.current = wslConfirmedChoiceRef.current;
        setWslScanChoice(wslConfirmedChoiceRef.current);
        setWslPreferenceError(backendErrorLine(error, "save your WSL choice"));
      } else {
        // The sole gate only invokes `start` after verification. A downstream
        // discovery error therefore does not turn into a false preference error.
        wslConfirmedChoiceRef.current = requestedEnabled;
        wslRequestedChoiceRef.current = requestedEnabled;
        setWslScanChoice(requestedEnabled);
      }
      throw error;
    } finally {
      if (sequence === wslPreferenceSequenceRef.current) setWslPreferencePending(false);
    }
  }, []);

  // Probe which AI tools are installed on this PC (and the saved WSL-scan choice)
  // so the Deep Scan dialog lists only what's present. Pure existence checks — no
  // wsl.exe, no scan — safe at startup and refreshed whenever the dialog opens.
  useEffect(() => {
    void refreshInstalledApps();
    void refreshWslScanPreference();
  }, [refreshInstalledApps, refreshWslScanPreference]);

  useEffect(() => {
    if (!addProjectsVisible) return;
    void refreshInstalledApps();
    // Re-read on every open; the dialog never assumes its startup snapshot is
    // still the backend's effective WSL gate.
    void refreshWslScanPreference();
  }, [addProjectsVisible, refreshInstalledApps, refreshWslScanPreference]);

  useEffect(() => {
    window.localStorage.setItem(PERFORMANCE_MODE_STORAGE_KEY, performanceMode);
    void api.performanceSetMode(performanceMode).catch((error) => {
      setStatusText(backendErrorLine(error, "change the scan speed"));
    });
  }, [performanceMode]);

  useLayoutEffect(() => {
    window.localStorage.setItem(THEME_MODE_STORAGE_KEY, themeMode);
    // Mirror the theme onto <html> so large surfaces behind the app shell
    // (body/root background) follow OLED dark instead of bleeding light.
    document.documentElement.setAttribute("data-theme", themeMode);
  }, [themeMode]);

  useEffect(() => {
    window.localStorage.setItem(ADVANCED_MODE_STORAGE_KEY, String(advancedMode));
  }, [advancedMode]);

  useEffect(() => {
    window.localStorage.setItem(SHOW_PROJECT_PATHS_STORAGE_KEY, String(showAllProjectPaths));
  }, [showAllProjectPaths]);
  const setSearchIncludeCodeDefault = useCallback((value: boolean) => {
    setSearchIncludeCodeDefaultState(value);
    setDocumentSearchLevel(value ? "code" : "docs");
    try {
      window.localStorage.setItem(SEARCH_INCLUDE_CODE_STORAGE_KEY, String(value));
    } catch {
      // The choice still applies until Code Hangar closes.
    }
  }, []);

  useEffect(() => {
    primaryViewRef.current = primaryView;
    activeViewRef.current = { primaryView, settingsView };
  }, [primaryView, settingsView]);
  useEffect(() => {
    selectedProjectIdRef.current = selectedProjectId;
  }, [selectedProjectId]);
  useEffect(() => {
    // One-shot and per-visit state: the ready card belongs to one arrival on the
    // Overview, and a step's message to one stay in Review & clean.
    if (primaryView !== "overview") setReadyCardPending(false);
    if (primaryView !== "review") setLastMutationStep(null);
  }, [primaryView]);

  useEffect(() => {
    window.localStorage.setItem(SHOW_TOPBAR_NAV_STORAGE_KEY, String(showTopbarNav));
  }, [showTopbarNav]);

  useEffect(() => {
    window.localStorage.setItem(PROJECT_SORT_STORAGE_KEY, projectSort);
    window.localStorage.setItem(PROJECT_APP_FILTER_STORAGE_KEY, projectAppFilter);
    // Not projectStatusFilter itself: a filter Show turned on isn't remembered.
    window.localStorage.setItem(PROJECT_STATUS_FILTER_STORAGE_KEY, savedProjectStatusFilterRef.current);
    window.localStorage.setItem(SESSION_SORT_STORAGE_KEY, sessionSort);
    window.localStorage.setItem(SESSION_APP_FILTER_STORAGE_KEY, sessionAppFilter);
  }, [projectSort, projectAppFilter, projectStatusFilter, sessionSort, sessionAppFilter]);

  useEffect(() => {
    window.localStorage.setItem(DISCOVERY_INCLUDE_LOOSE_STORAGE_KEY, String(deepScanIncludeLoose));
  }, [deepScanIncludeLoose]);

  useEffect(() => {
    window.localStorage.setItem(DISCOVERY_INCLUDE_AGENTS_STORAGE_KEY, String(deepScanIncludeAgents));
  }, [deepScanIncludeAgents]);

  useEffect(() => {
    // AI apps see exactly the conversations the list shows (the options of the last "Find
    // Sessions", else these): Code Hangar keeps what it includes now.
    const include = readInventoryIncludeOptions();
    void api
      .sessionViewOptionsSet(include?.loose ?? deepScanIncludeLoose, include?.agents ?? deepScanIncludeAgents)
      .catch(() => undefined);
  }, [deepScanIncludeLoose, deepScanIncludeAgents]);

  useEffect(() => {
    // Cache the latest discovery report so the next launch can hydrate the session
    // grouping + Active/Archived split instantly. The snapshot is inventory data
    // (project names, absolute paths, session-transcript paths), so it goes to the
    // DPAPI-protected backend store — NEVER plaintext localStorage
    // (SECURITY_INVARIANTS.md, "Caches and other files"). Size-guarded so a huge inventory can't bloat it.
    if (!projectDiscoveryReport) return;
    try {
      const payload = JSON.stringify({ savedAt: Date.now(), report: projectDiscoveryReport });
      if (payload.length <= 3_500_000) {
        void api.cacheDiscoverySnapshot(payload).catch(() => {
          setStatusText("Couldn't save the projects and conversations found for next time. Code Hangar will look for them again at the next start.");
        });
      }
    } catch {
      // Serialization failure is non-fatal: the background rediscovery still rebuilds
      // the inventory on the next launch.
    }
  }, [projectDiscoveryReport]);

  useEffect(() => {
    window.localStorage.setItem(APPEARANCE_STORAGE_KEY, JSON.stringify(appearance));
  }, [appearance]);

  useEffect(() => {
    // A replay shows hidden examples only while it runs, so its temporary automatic
    // setting is never saved: the saved choice survives a quit or crash mid-replay.
    // startTour sets the origin before the temporary change; closeReplayTour and
    // previewShellOpenPath clear it before putting the saved choice back.
    if (tourReplayOriginRef.current?.demoPreference !== undefined) return;
    if (showDemoProjects === null) {
      window.localStorage.removeItem(SHOW_DEMO_PROJECTS_STORAGE_KEY);
      return;
    }
    window.localStorage.setItem(SHOW_DEMO_PROJECTS_STORAGE_KEY, String(showDemoProjects));
  }, [showDemoProjects]);

  useEffect(() => {
    // Dashboard totals and footprints follow the same demo-project visibility as
    // the sidebar. Drop the previous visibility snapshot so the next dashboard
    // load cannot briefly contradict the project list.
    dashboardAutoLoadAttemptedRef.current = false;
    dashboardFailedRevisionRef.current = null;
    setDashboard(null);
  }, [demosVisible]);

  const choosePerformanceMode = useCallback((mode: PerformanceMode) => {
    setPerformanceMode(mode);
    setStatusText(performanceStatusText(mode));
    setHoverHelp(performanceHelpText(mode));
  }, []);

  const loadSystemResourceProfile = useCallback(async () => {
    setResourceProfileLoading(true);
    setResourceProfileError(null);
    try {
      const profile = await api.systemResourceProfile();
      setResourceProfile(profile);
      setStatusText("Checked this PC.");
      setHoverHelp("This check stays on this PC. It shows what Balanced, Faster and Maximum use here.");
    } catch (error) {
      setResourceProfileError(backendErrorText(error));
      setStatusText(backendErrorLine(error, "check this PC"));
    } finally {
      setResourceProfileLoading(false);
    }
  }, []);

  // Attempt the profile automatically ONCE per visit to this pane, not once per
  // render that finds it missing. A failed read leaves `resourceProfile` null and
  // `resourceProfileLoading` false, which is exactly the state this effect's
  // guard treats as "not tried yet" - so without the latch, a machine that
  // cannot answer gets asked again the instant it finishes refusing, forever,
  // for as long as the pane is open. "Still missing" is not "ask again".
  // Retrying stays available and explicit: the Analyze this PC button.
  const resourceProfileAutoAttempted = useRef(false);
  useEffect(() => {
    if (primaryView !== "settings" || settingsView !== "advanced") {
      // Leaving the pane re-arms the single attempt, so coming back tries once.
      resourceProfileAutoAttempted.current = false;
      return;
    }
    if (resourceProfile || resourceProfileLoading || resourceProfileAutoAttempted.current) {
      return;
    }
    resourceProfileAutoAttempted.current = true;
    let cancelled = false;
    void afterFirstPaint().then(() => {
      if (!cancelled) void loadSystemResourceProfile();
    });
    return () => {
      cancelled = true;
    };
  }, [loadSystemResourceProfile, primaryView, resourceProfile, resourceProfileLoading, settingsView]);

  // "Start over" restarts the app with an empty list. Once the list is open,
  // say once what really happened at this launch (the backend's notice) and
  // offer the next step: add projects again, or open Recovery if it isn't back.
  // The remembered choice identifies the request if its outcome is unavailable.
  const startOverNoticeCheckedRef = useRef(false);
  useEffect(() => {
    if (!inventoryReady || startOverNoticeCheckedRef.current) return;
    startOverNoticeCheckedRef.current = true;
    const remembered = takeStartOverNotice();
    void api.startupStatus()
      .then((status) => status.notice ?? null, () => undefined)
      .then((backendNotice) => {
        const moment = startOverMoment(backendNotice, remembered);
        if (!moment) {
          // Temporary looks left over from an older version or an earlier session
          // were tidied at startup: said once, and only when there were any.
          if (backendNotice?.code === "leftover_looks_removed" || backendNotice?.code === "data_file_shrunk") {
            setStatusText(backendNotice.detail);
            showMoment({ tone: backendNotice.tone === "attention" ? "attention" : "success", title: backendNotice.title, detail: backendNotice.detail, durationMs: 12000 });
          }
          return;
        }
        // A start over that worked opens one window: the Add projects welcome,
        // headed by what happened. Notices that need attention stay their own,
        // and so does this one when a file opened from Windows owns the screen.
        const welcome = startOverWelcome(moment);
        if (welcome && !shellOpenHasPriorityRef.current) {
          setStatusText(`${moment.title}.`);
          setStartOverWelcomeNotice(welcome);
          return;
        }
        const action = moment.next === "add-projects"
          ? { label: "Add projects", run: () => setAddProjectsVisible(true) }
          : moment.next === "recovery"
            ? { label: "Open Recovery", run: () => showRecovery() }
            : moment.next === "project-folders"
              ? { label: "Open Project folders", run: () => showSettings("folders") }
              : undefined;
        // The status bar only names what happened; the moment carries the detail and the next step.
        setStatusText(`${moment.title}.`);
        showMoment({ tone: moment.tone, title: moment.title, detail: moment.detail, action, durationMs: 20000 });
      });
    // showRecovery and showSettings are declared further down and are only called from the
    // moment's button, long after this render, so they stay out of the dependency list.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [inventoryReady, showMoment]);

  // The folded start-over welcome, in either order: whether startup already
  // opened Add projects or the notice came first, the dialog shows it once.
  const startOverWelcomeShownRef = useRef(false);
  useEffect(() => {
    const step = startOverWelcomeStep({
      pending: startOverWelcomeNotice !== null,
      dialogVisible: addProjectsVisible,
      shown: startOverWelcomeShownRef.current,
      startupResolved: startupRouteResolved,
      tourActive
    });
    if (step === "shown") startOverWelcomeShownRef.current = true;
    else if (step === "clear") {
      startOverWelcomeShownRef.current = false;
      setStartOverWelcomeNotice(null);
    } else if (step === "open") setAddProjectsVisible(true);
  }, [addProjectsVisible, startOverWelcomeNotice, startupRouteResolved, tourActive]);

  useEffect(() => {
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void afterFirstPaint().then(() => {
        if (cancelled) return;
        api.recoveryPending()
          .then((pending) => {
            if (cancelled) return;
            setRecoveryState(pending);
            if (pending.pending) {
              setStatusText("An earlier action didn't finish. Choose what to do before any file action.");
              setBackgroundStatus("An earlier action didn't finish.");
            }
          })
          .catch((error) => {
            if (cancelled) return;
            setStatusText(backendErrorLine(error, "check for unfinished actions"));
          });
      });
    }, 600);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, []);

  const updateHoverHelp = useCallback((event: { target: EventTarget | null }) => {
    if (!(event.target instanceof Element)) return;
    setHoverHelp(event.target.closest<HTMLElement>("[data-help]")?.dataset.help ?? null);
  }, []);

  const refreshHoverHelpAfterAction = useCallback((event: MouseEvent<HTMLElement>) => {
    const pointerInitiated = event.detail > 0;
    const { clientX, clientY } = event;
    window.requestAnimationFrame(() => {
      const element = pointerInitiated ? document.elementFromPoint(clientX, clientY) : null;
      const underlyingHelp = element?.closest<HTMLElement>("[data-help]")?.dataset.help;
      setHoverHelp(postActionHoverHelp(pointerInitiated, underlyingHelp));
    });
  }, []);

  const loadDashboardData = useCallback(async (quiet = false) => {
    if (dashboardLoading) return;
    setDashboardLoading(true);
    if (!quiet) {
      setBackgroundStatus("Loading project sizes and AI app details…");
    }
    const revision = footprintRevision;
    try {
      const [dashboardSummary, adapterSummaries] = await Promise.all([
        api.dashboardSummary(demosVisible),
        api.adaptersList()
      ]);
      setDashboard(dashboardSummary);
      dashboardFootprintRevisionRef.current = revision;
      setAdapters(adapterSummaries);
      dashboardFailedRevisionRef.current = null;
      setDashboardLoadError(null);
    } catch (error) {
      dashboardFailedRevisionRef.current = revision;
      setDashboardLoadError(backendErrorLine(error, "refresh the overview"));
      setStatusText(backendErrorLine(error, "refresh the overview"));
    } finally {
      setDashboardLoading(false);
      if (!quiet) {
        setBackgroundStatus(null);
      }
    }
  }, [dashboardLoading, demosVisible, footprintRevision]);

  const refreshSideData = useCallback(async () => {
    setBackgroundStatus("Updating the sidebar…");
    try {
      const [recent, pinned, scanRoots, protectedZones, securityStatus] = await Promise.all([
        api.recentItemsList(),
        api.pinnedItemsList(),
        api.rootsList(),
        api.zonesList(),
        api.securityStatus()
      ]);
      setRecentItems(recent);
      setPinnedItems(pinned);
      setRoots(scanRoots);
      setZones(protectedZones);
      setSecurity(securityStatus);
    } finally {
      setBackgroundStatus(null);
    }
  }, []);

  // While Code Hangar is still opening its project list, the permanent-delete check can't
  // run yet: it checks again by itself instead of waiting for a Refresh press.
  const [finalRemoveRecheck, setFinalRemoveRecheck] = useState(0);
  const finalRemoveRechecks = useRef(0);
  const refreshFinalRemovePreview = useCallback(async () => {
    if (!mutationAvailable) {
      setFinalRemovePreview(null);
      setFinalRemoveUnavailableReason(
        mutationCapabilityCheck === "ready"
          ? "This version of Code Hangar doesn't include file actions, so it can't delete anything permanently. Past actions still show here."
          : `${fileChangeCapabilityLabel(false, mutationCapabilityCheck)} Delete permanently stays off until Code Hangar confirms what this version can do. Past actions still show here.`
      );
      return "journalBlocked" as const;
    }
    setFinalRemovePreviewLoading(true);
    setFinalRemoveUnavailableReason(null);
    let dashboardConfirmedIdle = false;
    try {
      const dashboard = await api.mutationRecoveryDashboard();
      if (!dashboard.available) {
        setFinalRemovePreview(null);
        setFinalRemoveUnavailableReason(
          dashboard.message || "Code Hangar can't check whether another permanent delete is running, so Delete permanently is paused. Press Refresh to check again."
        );
        return "journalBlocked" as const;
      }
      const recoveryState = dashboard.finalRemove?.state;
      if (!(["idle", "active", "interrupted", "unknown"] as const).includes(recoveryState)) {
        throw new Error("Code Hangar got an unknown state for the last permanent delete, so another one can't start.");
      }
      const dashboardPhase = dashboard.finalRemove?.phase;
      if (dashboardPhase != null && !isFinalRemovePhase(dashboardPhase)) {
        throw new Error("Code Hangar got an unknown step for the last permanent delete, so it can't tell what was deleted. Another one can't start.");
      }
      if (recoveryState === "idle" && (
        dashboard.finalRemove.batchId != null
        || dashboard.finalRemove.jobId != null
        || dashboardPhase != null
      )) {
        throw new Error("Code Hangar's record of past actions contradicts itself: it says nothing is running but still names a permanent delete. Another one can't start.");
      }
      if (recoveryState !== "idle") {
        // The batch and job references stay out of this sentence: Recovery shows them
        // under Technical details from finalRemoveBatchId / finalRemoveJobId.
        const reason = dashboard.finalRemove.message
          || (recoveryState === "active"
            ? "A permanent delete is still running."
            : recoveryState === "interrupted"
              ? "The last permanent delete was interrupted."
              : "Code Hangar can't tell how the last permanent delete ended.");
        let reconciliationDetail = "";
        setFinalRemovePreview(null);
        setFinalRemoveExecutionUnknown(true);
        setMutationBusy(true);
        // Only a delete the record says is running holds off closing the window.
        // An interrupted or unknown one keeps new deletes off, but closing the
        // window can't change it, so it doesn't block closing.
        if (recoveryState === "active") {
          setRunningMutation((current) => current ?? { label: "Deleting files permanently", startedAt: Date.now(), task: "finalRemove" });
        }
        setFinalRemoveJobId(dashboard.finalRemove.jobId ?? null);
        setFinalRemoveBatchId(dashboard.finalRemove.batchId ?? null);
        setFinalRemoveProgress((current) => current
          && dashboard.finalRemove.batchId === current.batchId
          && dashboardPhase
          ? {
              ...current,
              phase: dashboardPhase
            }
          : null);
        if (dashboard.finalRemove.jobId && dashboard.finalRemove.batchId) {
          try {
            const status = await api.mutationFinalRemoveBatchStatus(dashboard.finalRemove.jobId);
            assertFinalRemoveBatchStatus(status, dashboard.finalRemove.batchId);
            setFinalRemoveProgress(status.progress);
            if (status.result) {
              setFinalRemoveResult(status.result);
              reconciliationDetail = " Its result is recorded, but no new permanent delete can start until Code Hangar confirms nothing is running.";
            }
          } catch (error) {
            reconciliationDetail = ` Code Hangar couldn't check it: ${presentBackendError(error).reason}.`;
          }
        }
        setFinalRemoveUnavailableReason(
          `${reason}${reconciliationDetail} Don't start it again. Another permanent delete can't start until Code Hangar confirms nothing is running.`
        );
        return "journalBlocked" as const;
      }
      dashboardConfirmedIdle = true;
      if (finalRemoveExecutionUnknown) {
        setFinalRemoveExecutionUnknown(false);
        setMutationBusy(false);
        setFinalRemoveJobId(null);
        setFinalRemoveBatchId(null);
        setFinalRemoveProgress(null);
        setFinalRemoveError(null);
        setMutationMessage("Code Hangar confirmed that no permanent delete is running. It checked again what can be deleted before turning Delete permanently back on.");
      }
      const preview = await api.mutationFinalRemovePreview({ kind: "allEligible" });
      assertFinalRemovePreviewContract(preview);
      setFinalRemovePreview(preview);
      return "ready" as const;
    } catch (error) {
      setFinalRemovePreview(null);
      if (isProjectListOpeningError(error) && finalRemoveRechecks.current < FINAL_REMOVE_MAX_RECHECKS) {
        finalRemoveRechecks.current += 1;
        window.setTimeout(() => setFinalRemoveRecheck((tick) => tick + 1), FINAL_REMOVE_RECHECK_MS);
      }
      if (!dashboardConfirmedIdle) {
        setFinalRemoveExecutionUnknown(true);
        // Keeps Delete permanently off; nothing is known to run, so closing stays allowed.
        setMutationBusy(true);
        setFinalRemoveUnavailableReason(
          `Code Hangar couldn't confirm that no permanent delete is running: ${presentBackendError(error).reason}. Delete permanently is paused until it can. Press Refresh to check again.`
        );
      } else {
        setFinalRemoveUnavailableReason(backendErrorParagraph(error, "check what can be deleted permanently"));
      }
      return dashboardConfirmedIdle ? "journalIdlePreviewUnavailable" as const : "journalBlocked" as const;
    } finally {
      setFinalRemovePreviewLoading(false);
    }
  }, [finalRemoveExecutionUnknown, mutationAvailable, mutationCapabilityCheck]);

  const refreshMutationActivity = useCallback(async (options: { silent?: boolean; cursors?: Array<number | null> } = {}) => {
    const listEpoch = appRemovalStateRef.current.list;
    const request = ++recoveryHistoryRequestRef.current;
    const cursors = options.cursors ?? recoveryHistoryCursorsRef.current;
    setRecoveryHistoryLoading(true);
    try {
      const [log, removals] = await Promise.all([
        api.mutationActivityLog(80, cursors[cursors.length - 1]),
        api.appRemovalsList()
      ]);
      if (appRemovalStateRef.current.list !== listEpoch || recoveryHistoryRequestRef.current !== request) return false;
      recoveryHistoryCursorsRef.current = cursors;
      setRecoveryHistoryPage(cursors.length);
      setMutationActivity(log);
      setRecoveryHistoryError(null);
      setAppRemovals(removals);
      return true;
    } catch (error) {
      if (appRemovalStateRef.current.list === listEpoch && recoveryHistoryRequestRef.current === request) {
        setRecoveryHistoryError({ cause: error });
      }
      return false;
    } finally {
      if (recoveryHistoryRequestRef.current === request) setRecoveryHistoryLoading(false);
    }
  }, []);

  const changeRecoveryHistoryPage = (direction: "newer" | "older") => {
    if (recoveryHistoryLoading || mutationBusy) return;
    const cursors = recoveryHistoryCursorsRef.current;
    if (direction === "newer") {
      if (cursors.length > 1) void refreshMutationActivity({ cursors: cursors.slice(0, -1) });
    } else {
      const next = mutationActivity?.storedEntriesNextBeforeId;
      if (next != null) void refreshMutationActivity({ cursors: [...cursors, next] });
    }
  };

  const refreshRecoveryData = useCallback(async () => {
    const [historyCurrent, cleanupCurrent] = await Promise.all([
      refreshMutationActivity(),
      refreshFinalRemovePreview()
    ]);
    return historyCurrent && (cleanupCurrent === "ready" || (!mutationAvailable && mutationCapabilityCheck === "ready"));
  }, [mutationAvailable, mutationCapabilityCheck, refreshFinalRemovePreview, refreshMutationActivity]);

  // After any restore was sent (whatever its answer): the tree's move marks no
  // longer hold (moved files may be back), and Delete permanently counts again
  // from the same fresh state as Recovery's list, so no count is left from before.
  // Run once the restore let go of the busy state.
  const afterRestoreSent = useCallback(() => {
    setTreeMoveMarks(EMPTY_TREE_MOVE_MARKS);
    void refreshFinalRemovePreview();
  }, [refreshFinalRemovePreview]);

  // Recover a persisted "remove from AI apps" from the Recover view (survives restarts,
  // unlike the in-session Undo). Restores the registry files, then refreshes.
  const restoreAppRemoval = useCallback(async (id: string, projectName: string) => {
    const request = ++appRemovalStateRef.current.request;
    appRemovalStateRef.current.list += 1;
    const scope = mutationRestoreScopeRef.current;
    const canReport = () => appRemovalStateRef.current.request === request && mutationRestoreScopeRef.current === scope;
    let restored = false;
    let outcome: string;
    try {
      await api.appRemovalRestore(id);
      restored = true;
      outcome = `Restored ${projectName} to its AI apps' project lists. Reopen the app to see it.`;
    } catch (error) {
      outcome = `Couldn't fully restore ${projectName} to its AI apps' project lists: ${presentBackendError(error).reason}. Some may already be back. Press Refresh in Recovery and check what's left before you try again.`;
    }
    const listEpoch = ++appRemovalStateRef.current.list;
    if (restored) {
      // Only clear the in-session Undo banner if IT is the removal we just restored — restoring
      // an older entry from Recover must not silently drop the one-click Undo for a different,
      // still-removed project.
      setAppRemovalUndo((current) => (current?.id === id ? null : current));
      // The command confirmed completion. A failed list reload must not leave this
      // same record displayed as a fresh Restore action.
      setAppRemovals((current) => current.filter((removal) => removal.id !== id));
    }
    if (canReport()) setStatusText(outcome);
    const warnings = await refreshCompletedMutationViews([
      { label: "AI-app recovery history", run: async () => {
        const removals = await api.appRemovalsList();
        if (appRemovalStateRef.current.list === listEpoch) setAppRemovals(removals);
      } }
    ]);
    if (canReport() && warnings.length > 0) {
      setStatusText(`${outcome} The Recovery list didn't refresh (${warnings.join("; ")}). Press Refresh to update it; don't restore this project again.`);
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    const timer = window.setTimeout(() => {
      void afterFirstPaint().then(() => {
        if (cancelled) return;
        api.mutationModeStatus()
          .then((available) => {
            if (cancelled) return;
            setMutationAvailable(available);
            setMutationCapabilityCheck("ready");
            if (available) {
              void refreshMutationActivity();
            }
          })
          .catch(() => {
            if (!cancelled) {
              setMutationAvailable(false);
              setMutationCapabilityCheck("unavailable");
            }
          });
      });
    }, 700);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [refreshMutationActivity]);

  useEffect(() => {
    void refreshFinalRemovePreview();
  }, [finalRemoveRecheck, refreshFinalRemovePreview]);

  // A load that no panel asked for (opening the screen) reports to both, since both lists need it.
  const refreshAutomation = useCallback(async (panel: AutomationPanel | "both" = "both") => {
    setAutomationBusy(true);
    setAutomationError(panel, null);
    try {
      const connectorApi = await requireConnectorApi();
      const status = await connectorApi.automationStatus();
      setAutomationStatus(status);
      if (status.enabled) {
        const [agents, activity] = await Promise.all([
          connectorApi.automationAgents(),
          connectorApi.automationActivity(100)
        ]);
        setAutomationAgents(agents);
        setAutomationActivity(activity);
      } else {
        setAutomationAgents([]);
        setAutomationActivity([]);
      }
    } catch (error) {
      setAutomationError(panel, backendErrorLine(error, "load your other AI tools"));
    } finally {
      setAutomationBusy(false);
    }
  }, [setAutomationError]);

  useEffect(() => {
    // The compile-time frontend marker decides whether this module exists. Query
    // the backend independently so a mismatched Connector executable can report
    // "not compiled" instead of leaving a blank panel while security is loading.
    if (primaryView === "settings" && settingsView === "connector" && connectorFrontendBuild && shellViewer === null) {
      void refreshAutomation();
    }
  }, [primaryView, refreshAutomation, settingsView, shellViewer]);

  const registerAutomation = useCallback(async (name: string, scopes: string[], projectIds: number[]) => {
    setAutomationBusy(true);
    setAutomationError("manual", null);
    try {
      const connectorApi = await requireConnectorApi();
      const credential = await connectorApi.automationRegister(name, scopes, projectIds);
      setAutomationCredential(credential);
      setStatusText(`Access key created for ${credential.agent.name}. Copy it now: it's shown only once.`);
      const [agents, activity] = await Promise.all([connectorApi.automationAgents(), connectorApi.automationActivity(100)]);
      setAutomationAgents(agents);
      setAutomationActivity(activity);
    } catch (error) {
      setAutomationError("manual", backendErrorLine(error, "create the access key"));
    } finally {
      setAutomationBusy(false);
    }
  }, [setAutomationError]);

  const pairAutomationCli = useCallback(async (profile: string, scopes: string[], projectIds: number[]) => {
    setAutomationBusy(true);
    setAutomationError("cli", null);
    try {
      const connectorApi = await requireConnectorApi();
      const pairing = await connectorApi.automationCliPair(profile, scopes, projectIds);
      setAutomationCliPairing(pairing);
      setStatusText(`Code Hangar CLI profile ${pairing.profile} paired. Its access key stayed in Windows Credential Manager.`);
      const [agents, activity] = await Promise.all([connectorApi.automationAgents(), connectorApi.automationActivity(100)]);
      setAutomationAgents(agents);
      setAutomationActivity(activity);
    } catch (error) {
      setAutomationError("cli", backendErrorLine(error, "pair the Code Hangar CLI"));
    } finally {
      setAutomationBusy(false);
    }
  }, [setAutomationError]);

  const revokeAutomation = useCallback(async (agentId: number, panel: AutomationPanel) => {
    const toolName = automationAgents.find((agent) => agent.id === agentId)?.name ?? "this tool";
    if (!(await requestConfirm(
      `Remove ${toolName}'s access? Its access key and any 10-minute file permissions stop working. Your files don't change.`,
      { confirmLabel: "Remove access", cancelLabel: "Keep access", tone: "danger", acknowledgeLabel: `I understand ${toolName} will stop working with Code Hangar.` }
    ))) return;
    setAutomationBusy(true);
    setAutomationError(panel, null);
    let failure: string | null = null;
    try {
      const connectorApi = await requireConnectorApi();
      await connectorApi.automationRevoke(agentId);
      setAutomationCredential((current) => current?.agent.id === agentId ? null : current);
      setAutomationCliPairing((current) => current?.agent.id === agentId ? null : current);
      setStatusText(`Access removed. ${toolName} can no longer use its access key.`);
    } catch (error) {
      failure = backendErrorLine(error, "remove access");
    } finally {
      // The revoke can succeed in Code Hangar and still report an error about the Credential
      // Manager entry; the list must show what Code Hangar now holds either way. The reload
      // clears this panel's error, so the revoke's own error is shown after it.
      await refreshAutomation(panel).catch(() => undefined);
      if (failure) setAutomationError(panel, failure);
      setAutomationBusy(false);
    }
  }, [automationAgents, refreshAutomation, requestConfirm, setAutomationError]);

  const forgetRevokedAutomation = useCallback(async (agentId: number, panel: AutomationPanel) => {
    setAutomationBusy(true);
    setAutomationError(panel, null);
    try {
      const connectorApi = await requireConnectorApi();
      await connectorApi.automationForgetRevoked(agentId);
      setStatusText("Taken off the list. Its access is already removed, and its past requests stay in the activity list.");
      await refreshAutomation(panel);
    } catch (error) {
      setAutomationError(panel, backendErrorLine(error, "remove it from the list"));
    } finally {
      setAutomationBusy(false);
    }
  }, [refreshAutomation, setAutomationError]);

  const grantAutomationRead = useCallback(async (agentId: number, nodeId: number) => {
    setAutomationBusy(true);
    setAutomationError("manual", null);
    try {
      const connectorApi = await requireConnectorApi();
      await connectorApi.automationGrantRead(agentId, nodeId, 10);
      setStatusText("The tool can read this file for 10 minutes. Private and protected contents stay hidden from it.");
      setAutomationActivity(await connectorApi.automationActivity(100));
    } catch (error) {
      setAutomationError("manual", backendErrorLine(error, "let the tool read this file"));
    } finally {
      setAutomationBusy(false);
    }
  }, [setAutomationError]);

  // Manual tool setup copies an access key and an address, not a path: say which one.
  const copyAutomationText = useCallback(async (value: string, label = "Text") => {
    try {
      if (!navigator.clipboard?.writeText) throw new Error("Clipboard unavailable");
      await navigator.clipboard.writeText(value);
      setStatusText(`${label} copied.`);
    } catch {
      setStatusText("Couldn't copy: the clipboard isn't available here. Select the text and copy it instead.");
    }
  }, []);

  // After a project leaves Code Hangar's list, nothing may keep pointing at it:
  // Back to <project>, the tabs and Check again would act on a project that is
  // gone. Same reset as removing the selected project from the sidebar, except
  // that Review & clean stays open so the removal checklist stays in view. With
  // nothing selected there, no cleanup check starts by itself.
  const clearRemovedProjectWorkspace = useCallback((projectId: number) => {
    if (selectedProjectIdRef.current !== projectId) return;
    const runningCheck = planJobIdRef.current;
    if (runningCheck) void api.operationPlanCancel(runningCheck).catch(() => undefined);
    selectionSeq.current += 1;
    beginProject(null);
    manualPreviewClearProjectRef.current = null;
    setFolderExplanation(null);
    setRelationships(null);
    setRelationshipsMembership(null);
    setRelationshipsLoading(false);
    setFileOrphanLoading(false);
    setPlanTargetNode(null);
    setOperationPlan(null);
    setRiskReport(null);
    setPlanJobId(null);
    setPlanJobStatus(null);
    setPlanLoading(false);
    setPreview(null);
    setTabs([]);
    setBackStack([]);
    setForwardStack([]);
    selectedProjectIdRef.current = null;
    setSelectedProjectId(null);
  }, [beginProject]);

  const runMutationBackup = useCallback(async () => {
    setLastMutationStep("backup");
    // Every refusal below has to say something. A button that is enabled and
    // then does nothing when pressed is worse than a disabled one: the first
    // version of this returned silently on both guards, and pressing Back up
    // from a check reached by the sidebar looked like the app was broken. The
    // guards themselves are right; only their silence was not.
    if (!activeOperationPlan) {
      setMutationMessage("Run the cleanup check before backing up. Nothing was copied.");
      return;
    }
    if (mutationBusy) {
      setMutationMessage("Another backup or move is running. Wait for it to finish, then back up. Nothing was copied.");
      return;
    }
    const reviewScope = mutationReviewScopeRef.current;
    if (!reviewScope) {
      // The scope is only held while the review route itself is open, so a plan
      // can be loaded with no scope behind it — which is exactly the state a
      // review opened from the sidebar lands in.
      setMutationMessage("This cleanup check isn't the one open now, so it can't be used for a backup. Press Check again, then back up. Nothing was copied.");
      return;
    }
    const reviewIsCurrent = () => mutationReviewScopeRef.current === reviewScope;
    // A refusal that says to press Check again means this check is out of date,
    // so a backup made for it can't be used to move anyway. Unlink it (its files
    // stay on disk and in Recovery) so Check again is no longer disabled. Both the
    // private-files list and the backup itself run the same checks, so both use this.
    const unlinkBackupIfCheckOutdated = (error: unknown) => {
      if (reviewIsCurrent() && ["checkOutdated", "linkCheckRunning", "notFullyScanned"].includes(presentBackendError(error).code)) {
        setMutationBackupId(null);
      }
    };
    // Kept outside the try so a stopped backup can say where its partial copies are.
    let destination: string | null = null;
    setMutationBusy(true);
    setRunningMutation({ label: `Backing up ${activeOperationPlan.target.displayName}`, startedAt: Date.now(), task: "backup" });
    try {
      // Before copying secrets into the backup, show the private and protected
      // files and the links. Links may later block the move; this backup step
      // never promises that the project folder will become empty.
      if (mutationIncludeProtected) {
        try {
          const preview = await api.mutationPreviewProtected(activeOperationPlan);
          if (!reviewIsCurrent()) {
            setMutationMessage("Backup stopped because the cleanup check changed. Press Check again, then back up. No backup was started.");
            return;
          }
          if (preview.protected.length === 0 && preview.reparse.length === 0) {
            setMutationMessage("No private or protected files or links to warn about. Choose a folder for the backup.");
          } else {
            const disclosure = backupDisclosure(preview.protected, preview.reparse);
            if (!(await requestConfirm(disclosure.message, {
              confirmLabel: disclosure.confirmLabel,
              tone: "danger",
              acknowledgeLabel: disclosure.acknowledgeLabel
            }))) {
              setMutationMessage("Backup cancelled. Nothing was copied, moved or deleted.");
              return;
            }
          }
        } catch (error) {
          unlinkBackupIfCheckOutdated(error);
          setMutationMessage(backendErrorParagraph(error, "list the private and protected files", { unchanged: "Nothing was copied." }));
          return;
        }
      }
      if (!reviewIsCurrent()) {
        setMutationMessage("Backup stopped because the cleanup check changed. No backup was started.");
        return;
      }
      destination = await api.pickFolder("Choose a folder for the backup");
      if (!destination) {
        // A picker the person closed is their choice, not an error to report.
        setMutationMessage(null);
        return;
      }
      if (!reviewIsCurrent()) {
        setMutationMessage("Backup stopped because the cleanup check changed while you chose a folder. No backup was started.");
        return;
      }
      // Each backup asks for its own one-use permission, and only once the folder is chosen: closing the warning or
      // the picker spends nothing, and a slow picker can't outlive the permission.
      let token: string;
      try {
        token = (await api.mutationTokenIssue("enter_mutation_mode")).token;
      } catch (error) {
        setMutationMessage(backendErrorParagraph(error, "start the backup", { unchanged: "Nothing was copied." }));
        return;
      }
      if (!reviewIsCurrent()) {
        setMutationMessage("Backup stopped because the cleanup check changed. No backup was started.");
        return;
      }
      awaitWindowsAnswer(
        "Waiting for your answer in Windows. Nothing is copied until you answer the Windows question.",
        "Backing up: copying the files and checking every copy. Your originals stay where they are…"
      );
      const result = await api.mutationBackupStart(activeOperationPlan, destination, mutationBackupLevel, mutationAllowSameVolume, mutationIncludeProtected, token).finally(windowsCallReturned);
      // Remember the backup so the move is allowed (no move without a
      // backup of this exact check). Deleting permanently later needs its own
      // safety archive, which is proved separately.
      const acceptedForCurrentReview = reviewIsCurrent();
      if (acceptedForCurrentReview) setMutationBackupId(result.verified ? result.backupId : null);
      const backupOutcome = result.verified
        ? `Backup #${result.backupId} done: every copy checked (${result.itemCount} file${result.itemCount === 1 ? "" : "s"}, ${formatBytes(result.totalBytes)}).`
        : `Backup #${result.backupId} finished, but not every copy could be checked, so it doesn't count as a backup. Your originals stayed where they are, and moving stays off.`;
      const outcome = acceptedForCurrentReview
        ? `${backupOutcome}${result.verified ? " Next: move them to a recovery folder." : ""}`
        : `${backupOutcome} This backup is for ${activeOperationPlan.target.displayName}, not the check that's open now, so it can't be used to move files here. Back up again from this check.`;
      setMutationMessage(outcome);
      setStatusText(result.verified ? `Backup done. Its list of files is at ${result.manifestPath}.` : "The backup couldn't be checked, so moving stays off.");
      try {
        await refreshMutationActivity();
      } catch (refreshError) {
        setMutationMessage(`${outcome} Recovery's list couldn't refresh (${presentBackendError(refreshError).reason}). Press Refresh in Recovery.`);
      }
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      const cancelled = detail.startsWith("operation cancelled: ");
      if (!cancelled) unlinkBackupIfCheckOutdated(error);
      setMutationMessage(cancelled ? detail.slice("operation cancelled: ".length) : backendErrorParagraph(error, "back up", { unchanged: "Your originals stay where they are." }));
      // A stop before the first copy (while the files were listed or checked) leaves no partial copies.
      const stoppedBeforeCopying = cancelled && /before anything was copied/.test(detail);
      setStatusText(stoppedBeforeCopying
        ? "You stopped the backup before anything was copied. Your originals stayed where they are."
        : cancelled
        ? `You stopped the backup. Your originals stayed where they are. The partial copies${destination ? ` in ${destination}` : ""} aren't a backup, so use an empty folder next time.`
        : "The backup didn't finish, so moving stays off. Read the message before trying again.");
    } finally {
      setMutationBusy(false);
    }
  }, [activeOperationPlan, awaitWindowsAnswer, mutationAllowSameVolume, mutationBackupLevel, mutationBusy, mutationIncludeProtected, refreshMutationActivity, requestConfirm, windowsCallReturned]);

  const removeProjectFromApps = useCallback(
    async (project: ProjectSummary, armUndo = true) => {
      const request = ++appRemovalStateRef.current.request;
      appRemovalStateRef.current.list += 1;
      const scope = mutationRestoreScopeRef.current;
      const canReport = () => appRemovalStateRef.current.request === request && mutationRestoreScopeRef.current === scope;
      try {
        const removal = await api.removeProjectFromApps(project.id);
        const listEpoch = ++appRemovalStateRef.current.list;
        if (!removal || removal.records.length === 0) {
          if (canReport()) {
            setStatusText(`${project.name} isn't in the project list of any AI app Code Hangar can remove it from (${supportedRemovalAppNames()}). Nothing changed.`);
            setAppRemovalUndo(null);
          }
          return true;
        }
        const apps = [...new Set(removal.records.map((record) => record.app))].join(", ");
        // The durable Undo restores by id (same path as Recover) — it survives navigation,
        // rebuilds and restarts, unlike the old in-memory records round-trip.
        if (canReport()) {
          if (armUndo) {
            setStatusText(`Removed ${project.name} from ${apps}. Code Hangar kept a backup of each entry: press Undo removal, or restore it from Recovery.`);
            setAppRemovalUndo({ name: project.name, id: removal.id });
          } else {
            setStatusText(`Removed ${project.name} from ${apps}. Code Hangar kept a backup of each entry, so you can restore it from Recovery.`);
            setAppRemovalUndo(null);
          }
        }
        const refreshWarnings = await refreshCompletedMutationViews([
          { label: "AI-app recovery history", run: async () => {
            const removals = await api.appRemovalsList();
            if (appRemovalStateRef.current.list === listEpoch) setAppRemovals(removals);
          } }
        ]);
        if (canReport() && refreshWarnings.length > 0) {
          const warning = `Removed from the AI apps and backed up, but Recovery's list couldn't refresh (${refreshWarnings.join("; ")}). Press Refresh in Recovery.`;
          setStatusText(warning);
          setMutationMessage((current) => current ? `${current} ${warning}` : warning);
        }
        return true;
      } catch (error) {
        const listEpoch = ++appRemovalStateRef.current.list;
        // A partial app cleanup is persisted by the backend before it reports an error.
        // Surface that outcome and refresh any recovery records it did create.
        if (canReport()) setStatusText(`Removing it from the AI apps didn't fully work: ${presentBackendError(error).reason}. Some apps may already have changed; Recovery lists every entry that was backed up.`);
        await refreshCompletedMutationViews([
          { label: "AI-app recovery history", run: async () => {
            const removals = await api.appRemovalsList();
            if (appRemovalStateRef.current.list === listEpoch) setAppRemovals(removals);
          } }
        ]);
        return false;
      }
    },
    []
  );

  const runMutationMove = useCallback(async () => {
    setLastMutationStep("move");
    // Same reason as the backup guards: the missing-backup gate below already
    // explains itself, so this one had no business being silent.
    if (!activeOperationPlan) {
      setMutationMessage("Run the cleanup check before moving anything. Nothing was moved.");
      return;
    }
    // The disabled Move button is not the only way in: the moment shown after a
    // backup also starts a move, and it draws above dialogs. A move must never
    // start while a backup or another move holds the files.
    if (mutationBusy) {
      setMutationMessage("Another backup or move is running. Wait for it to finish, then move. Nothing was moved.");
      return;
    }
    const deferredRemoval = pendingPostMoveUnregister.current;
    if (deferredRemoval?.fromHangar && activeOperationPlan.target.kind === "project"
      && deferredRemoval.project.id === activeOperationPlan.target.nodeId
      && blockCatalogRemovalForDrafts([deferredRemoval.project.id])) return;
    // Never move to a recovery folder without a backup of this check.
    if (mutationBackupId == null) {
      setMutationMessage("Back up first: a move needs a backup made for this cleanup check. Nothing was moved.");
      return;
    }
    const destination = await api.pickFolder("Choose a recovery folder");
    if (!destination) {
      // A picker the person closed is their choice, not an error to report.
      setMutationMessage(null);
      return;
    }
    // A folder the move would refuse (for example, on another drive) is refused
    // now, before the confirmation and before a permission is spent. Nothing
    // was recorded, so the backup stays ready for another folder.
    try {
      await api.mutationRecoveryFolderCheck(activeOperationPlan, destination);
    } catch (error) {
      setMutationMessage(backendErrorParagraph(error, "use that folder", { unchanged: "Your backup is still ready." }));
      return;
    }
    const removalForTarget = deferredRemoval && activeOperationPlan.target.kind === "project"
      && deferredRemoval.project.id === activeOperationPlan.target.nodeId ? deferredRemoval : null;
    const moveScope = activeOperationPlan.mutationScope;
    const confirmation = moveConfirmation({
      sourcePath: activeOperationPlan.target.path,
      destination,
      backupId: mutationBackupId,
      fileCount: moveScopeFileCount(moveScope, mutationIncludeProtected),
      fileBytes: moveScope ? moveScope.fileBytes + (mutationIncludeProtected ? moveScope.protectedFileBytes : 0) : null,
      retainedCount: moveScope?.retainedCount ?? 0,
      retainedWords: moveScope ? retainedItemsPhrase(moveScope) : undefined,
      removal: removalForTarget
        ? { name: removalForTarget.project.name, apps: projectRemovalAppNames(removalForTarget.project), fromApps: removalForTarget.fromApps, fromHangar: removalForTarget.fromHangar }
        : null
    });
    if (!(await requestConfirm(confirmation.message, {
      confirmLabel: confirmation.confirmLabel,
      tone: "danger",
      acknowledgeLabel: "I understand these files will leave the project folder.",
      // Advice only: the tick and the Move button never read it.
      extra: moveSecondOpinion
    }))) {
      setMutationMessage("Move cancelled. Nothing changed.");
      return;
    }
    const pendingRemoval = pendingPostMoveUnregister.current;
    if (pendingRemoval?.fromHangar && activeOperationPlan.target.kind === "project"
      && pendingRemoval.project.id === activeOperationPlan.target.nodeId
      && blockCatalogRemovalForDrafts([pendingRemoval.project.id])) return;
    setMutationBusy(true);
    // "Moving the folder movebatch (40 files) to Recovery": the files the move confirmation counted.
    setRunningMutation({ label: moveActivityLabel(activeOperationPlan.target, moveScopeFileCount(moveScope, mutationIncludeProtected)), startedAt: Date.now(), task: "move" });
    setLastMutationMove(null);
    try {
      // Each move asks for its own one-use permission, only after the folder and the confirmation: closing either
      // spends nothing.
      let token: string;
      try {
        token = (await api.mutationTokenIssue("enter_mutation_mode")).token;
      } catch (error) {
        setMutationMessage(backendErrorParagraph(error, "start the move", { unchanged: "Nothing was moved." }));
        return;
      }
      awaitWindowsAnswer(
        "Waiting for your answer in Windows. Nothing is moved until you answer the Windows question.",
        "Moving the files to the recovery folder…"
      );
      const result = await api.mutationMoveStart(activeOperationPlan, destination, mutationBackupId, mutationIncludeProtected, token).finally(windowsCallReturned);
      // A fresh backup is required before any later move.
      setMutationBackupId(null);
      setLastMutationMove({ ...result, targetNodeId: activeOperationPlan.target.nodeId });
      // The file tree's rows are from the last scan: mark what left and the sizes that still count it.
      void markTreeAfterMove(activeOperationPlan, result);
      // A stopped move is reported as stopped: its moved files were copied back
      // into the project and their recovery copies kept, so nothing was given up.
      setMutationMessage(mutationMoveCompletionMessage(result));
      setStatusText(result.cancelled
        ? "You stopped the move. Nothing was lost; the details are in Review & clean."
        : `Moved ${result.moved} file${result.moved === 1 ? "" : "s"} to the recovery folder.${result.retainedContent ? " Some items stay where they are, so the project folder and its listings stay." : ""}`);
      // If this move came from a "Remove project" that also asked to remove the
      // project from its lists, do it now that the folder has actually emptied —
      // but ONLY when the move that just completed is for that exact project (the
      // plan target), so a stale intent can never fire on an unrelated move.
      const pending = pendingRemoval;
      if (canFinishProjectRemoval(pending, activeOperationPlan.target, result) && pending) {
        if (pendingPostMoveUnregister.current === pending) {
          pendingPostMoveUnregister.current = null;
          setPendingRemovalNotice(null);
        }
        const removalBase = { project: pending.project, rootId: pending.rootId, filesMoved: result.moved, notes: pending.notes };
        const appsDone = pending.fromApps ? "done" as const : "not-asked" as const;
        try {
          if (pending.fromHangar && blockCatalogRemovalForDrafts([pending.project.id])) {
            setRemovalResult({ ...removalBase, apps: pending.fromApps ? "waiting" : "not-asked", hangar: "waiting", waitingForUnsaved: true });
            setMutationMessage(`${pending.project.name}'s files moved to the recovery folder. It's still listed in your AI apps and in Code Hangar because it has unsaved changes. Save or discard them, then press Remove from lists. The moved files can still be restored.`);
          } else if (pending.fromApps && !(await removeProjectFromApps(pending.project, false))) {
            setRemovalResult({ ...removalBase, apps: "failed", hangar: pending.fromHangar ? "waiting" : "not-asked" });
            setMutationMessage(`${pending.project.name}'s files moved to the recovery folder, but removing it from its AI apps didn't work. It stays in Code Hangar so you can try again with Remove from lists. The moved files can still be restored.`);
          } else if (pending.fromHangar) {
            if (blockCatalogRemovalForDrafts([pending.project.id])) {
              setRemovalResult({ ...removalBase, apps: appsDone, hangar: "waiting", waitingForUnsaved: true });
              setMutationMessage(`${pending.project.name}'s files moved to the recovery folder${pending.fromApps ? " and it was removed from its AI apps" : ""}. It's still in Code Hangar because it has unsaved changes. Save or discard them, then press Remove from lists.`);
            } else {
              if (pending.rootId != null) await api.rootsUnregister(pending.rootId, pending.notes?.keepNotes ?? true);
              else await api.projectsUnregister(pending.project.id, pending.notes?.keepNotes ?? true);
              setRemovalResult({ ...removalBase, apps: appsDone, hangar: "done" });
              clearRemovedProjectWorkspace(pending.project.id);
              setStatusText(`${pending.project.name}: files moved to the recovery folder${pending.fromApps ? ", removed from its AI apps" : ""} and removed from Code Hangar. To undo, restore it from Recovery.`);
            }
          } else {
            setRemovalResult({ ...removalBase, apps: appsDone, hangar: "not-asked" });
            setStatusText(`${pending.project.name}: files moved to the recovery folder${pending.fromApps ? " and removed from its AI apps" : ""}. To undo, restore it from Recovery.`);
          }
        } catch (error) {
          setRemovalResult({ ...removalBase, apps: appsDone, hangar: "failed" });
          setMutationMessage(`${pending.project.name}'s files moved to the recovery folder, but removing it from Code Hangar didn't work: ${presentBackendError(error).reason}. Press Remove from lists to try again.`);
        }
      }
      // Move and list outcomes are already known. A later display refresh cannot
      // undo them or prevent the list removals the person chose above.
      const refreshWarnings = await refreshCompletedMutationViews([
        { label: "Recovery history", run: refreshMutationActivity },
        { label: "Sidebar", run: refreshSideData },
        { label: "Project list", run: async () => {
          const loaded = await api.projectsList();
          setProjects(loaded);
          setProjectsFromCache(false);
        } }
      ]);
      if (refreshWarnings.length > 0) {
        setMutationMessage((current) => `${current ?? "The move finished."} Part of the screen didn't update (${refreshWarnings.join("; ")}). The move itself is recorded and unchanged.`);
      }
    } catch (error) {
      // A rejected response can follow recorded moves or a failed empty-folder
      // proof. Do not claim an undo, keep a ready-to-retry backup, or replay the
      // earlier removal intent against a later check. The one exception is a
      // move the backend proves moved nothing (or refused before it started):
      // every file is still where the backup found it, so the backup stays
      // ready and the card doesn't send the person back to "Back up".
      const presented = presentBackendError(error);
      const nothingMoved = moveLeftEveryFileInPlace(presented);
      if (!nothingMoved) setMutationBackupId(null);
      if (pendingPostMoveUnregister.current === pendingRemoval) {
        pendingPostMoveUnregister.current = null;
        setPendingRemovalNotice(null);
      }
      const retryRemoval = pendingRemoval ? " To remove the project from its lists, start Remove… again." : "";
      const outcome = nothingMoved
        ? `${presented.headline} ${[presented.detail, presented.nextStep].filter(Boolean).join(" ")} No AI app or Code Hangar list was changed.${retryRemoval}`
        : `The move didn't finish: ${presented.reason}. Some files may already have moved to the recovery folder. No AI app or Code Hangar list was changed. Open Recovery to see what moved before you try again${pendingRemoval ? "; to remove the project from its lists, start Remove… again" : ""}.`;
      setMutationMessage(outcome);
      setStatusText(nothingMoved
        ? "Nothing was moved. Your backup is still ready."
        : "The move didn't finish. Some files may have moved: check Recovery before you try again.");
      const refreshWarnings = await refreshCompletedMutationViews([
        { label: "Recovery history", run: refreshMutationActivity },
        { label: "Sidebar", run: refreshSideData },
        { label: "Project list", run: async () => {
          setProjects(await api.projectsList());
          setProjectsFromCache(false);
        } }
      ]);
      if (refreshWarnings.length > 0) {
        setMutationMessage(`${outcome} Part of the screen didn't update either (${refreshWarnings.join("; ")}).`);
      }
    } finally {
      setMutationBusy(false);
    }
  }, [activeOperationPlan, awaitWindowsAnswer, blockCatalogRemovalForDrafts, clearRemovedProjectWorkspace, markTreeAfterMove, moveSecondOpinion, mutationBackupId, mutationBusy, mutationIncludeProtected, refreshMutationActivity, refreshSideData, removeProjectFromApps, requestConfirm, windowsCallReturned]);

  const runMutationRestore = useCallback(async (entryId: number, originalPath?: string) => {
    if (mutationBusy) return;
    const scope = mutationRestoreScopeRef.current;
    const isCurrent = () => mutationRestoreScopeRef.current === scope;
    let dispatched = false;
    let reAddedRootId: number | null = null;
    setMutationBusy(true);
    setRunningMutation({ label: `Restoring ${fileNameForWrite(originalPath)} from Recovery`, startedAt: Date.now(), task: "restore" });
    try {
      let outcome: string;
      try {
        const confirmed = await requestConfirm(
          `Restore ${originalPath ?? "this file"} to where it was?\n\nCode Hangar moves it back from the recovery folder. If a file is already there, Code Hangar stops and overwrites nothing.`,
          { confirmLabel: "Restore 1 file" }
        );
        if (!isCurrent()) return;
        if (!confirmed) {
          setMutationMessage("Restore cancelled. Nothing changed.");
          return;
        }
        const token = (await api.mutationTokenIssue("enter_mutation_mode")).token;
        if (!isCurrent()) return;
        dispatched = true;
        awaitWindowsAnswer("Waiting for your answer in Windows. Nothing is restored until you answer the Windows question.", null);
        const result = await api.mutationRestoreStart(entryId, token).finally(windowsCallReturned);
        // Remember a conflict on the file's row, so Recovery still says why it's there.
        setRestoreRowOutcomes((current) => {
          const next = new Map(current);
          if (result.outcome === "conflict") next.set(entryId, "conflict");
          else next.delete(entryId);
          return next;
        });
        outcome = result.outcome === "conflict"
          ? `Didn't restore ${displayLocalPath(result.conflictPath ?? result.originalPath)}: a file is already there, and nothing was overwritten. Use Restore to another folder…, or move that file away and try again.`
          : `Restored ${displayLocalPath(result.restoredPath ?? result.originalPath)}.`;
        if (result.outcome !== "conflict") {
          // Review & clean no longer says the moved files are all in the recovery folder.
          setLastMutationMove(null);
          outcome += result.reregisteredPath
            ? ` The project folder ${displayLocalPath(result.reregisteredPath)} is back in your projects.`
            : " If its project isn't in your list any more, add the folder with Add projects.";
          if (result.reregisteredPath && typeof result.reregisteredRootId === "number") reAddedRootId = result.reregisteredRootId;
        }
      } catch (error) {
        const detail = presentBackendError(error).reason;
        if (dispatched) setRestoreRowOutcomes((current) => new Map(current).set(entryId, "unknown"));
        outcome = dispatched
          ? `Code Hangar can't confirm how the restore ended: ${detail}. The file may already have moved. Press Refresh in Recovery and check before you try again.`
          : `The restore didn't start: ${detail}. Nothing changed.`;
      }
      // Outside the restore's own try: the restore is done whatever the scan does.
      if (reAddedRootId !== null) outcome += ` ${restoredProjectScanNote(await scanRestoredProject([reAddedRootId]))}`;
      if (isCurrent()) setMutationMessage(outcome);
      const warnings = dispatched ? await refreshCompletedMutationViews([
        { label: "Recovery list", run: async () => {
          if (!(await refreshMutationActivity({ silent: true }))) throw new Error("it didn't reload");
        } },
        { label: "project list", run: async () => {
          const loaded = await api.projectsList();
          setProjects(loaded);
          setProjectsFromCache(false);
        } },
        { label: "sidebar", run: refreshSideData }
      ]) : [];
      if (isCurrent()) setMutationMessage(`${outcome}${warnings.length ? ` The screen didn't fully refresh (${warnings.join("; ")}). Press Refresh; don't restore this file again.` : ""}`);
    } finally {
      setMutationBusy(false);
      if (dispatched) afterRestoreSent();
    }
  }, [afterRestoreSent, awaitWindowsAnswer, mutationBusy, refreshMutationActivity, refreshSideData, requestConfirm, scanRestoredProject, windowsCallReturned]);

  const runMutationRestoreElsewhere = useCallback(async (entryId: number, originalPath?: string) => {
    if (mutationBusy) return;
    const scope = mutationRestoreScopeRef.current;
    const isCurrent = () => mutationRestoreScopeRef.current === scope;
    let dispatched = false;
    let reAddedRootId: number | null = null;
    setMutationBusy(true);
    setRunningMutation({ label: `Restoring ${fileNameForWrite(originalPath)} from Recovery to another folder`, startedAt: Date.now(), task: "restore" });
    try {
      let outcome: string;
      try {
        const destination = await api.pickFolder("Choose a folder to restore the file into");
        if (!isCurrent()) return;
        // Cancelling the folder picker is a choice, not an error: nothing to report.
        if (!destination) return;
        // A folder the restore would refuse (for example, on another drive) is refused
        // now, before the confirmation and before a permission is spent.
        try {
          await api.mutationRestoreFolderCheck(entryId, destination);
        } catch (error) {
          if (isCurrent()) setMutationMessage(backendErrorParagraph(error, "restore to that folder", { unchanged: "The file is still in the recovery folder." }));
          return;
        }
        if (!isCurrent()) return;
        const confirmed = await requestConfirm(
          `Restore ${originalPath ?? "this file"} into ${displayLocalPath(destination)}?\n\nCode Hangar keeps the file's folder structure inside the folder you chose. It never overwrites a file that's already there.`,
          { confirmLabel: "Restore to this folder" }
        );
        if (!isCurrent()) return;
        if (!confirmed) {
          setMutationMessage("Restore to another folder cancelled. Nothing changed.");
          return;
        }
        const token = (await api.mutationTokenIssue("enter_mutation_mode")).token;
        if (!isCurrent()) return;
        dispatched = true;
        awaitWindowsAnswer("Waiting for your answer in Windows. Nothing is restored until you answer the Windows question.", null);
        const result = await api.mutationRestoreToFolderStart(entryId, destination, token).finally(windowsCallReturned);
        outcome = result.outcome === "conflict"
          ? `Didn't restore to ${displayLocalPath(result.conflictPath ?? destination)}: a file is already there, and nothing was overwritten. Choose a different folder.`
          : `Restored to another folder: ${displayLocalPath(result.restoredPath ?? destination)}.`;
        if (result.outcome !== "conflict") {
          setLastMutationMove(null);
          outcome += result.reregisteredPath
            ? ` The original project folder ${displayLocalPath(result.reregisteredPath)} is back in your projects.`
            : " If its project isn't in your list any more, add the folder with Add projects.";
          if (result.reregisteredPath && typeof result.reregisteredRootId === "number") reAddedRootId = result.reregisteredRootId;
        }
      } catch (error) {
        const detail = presentBackendError(error).reason;
        outcome = dispatched
          ? `Code Hangar can't confirm how the restore to another folder ended: ${detail}. The file may already have moved. Press Refresh in Recovery and check before you try again.`
          : `The restore to another folder didn't start: ${detail}. Nothing changed.`;
      }
      if (reAddedRootId !== null) outcome += ` ${restoredProjectScanNote(await scanRestoredProject([reAddedRootId]))}`;
      if (isCurrent()) setMutationMessage(outcome);
      const warnings = dispatched ? await refreshCompletedMutationViews([
        { label: "Recovery list", run: async () => {
          if (!(await refreshMutationActivity({ silent: true }))) throw new Error("it didn't reload");
        } },
        { label: "project list", run: async () => {
          const loaded = await api.projectsList();
          setProjects(loaded);
          setProjectsFromCache(false);
        } },
        { label: "sidebar", run: refreshSideData }
      ]) : [];
      if (isCurrent()) setMutationMessage(`${outcome}${warnings.length ? ` The screen didn't fully refresh (${warnings.join("; ")}). Press Refresh; don't restore this file again.` : ""}`);
    } finally {
      setMutationBusy(false);
      if (dispatched) afterRestoreSent();
    }
  }, [afterRestoreSent, awaitWindowsAnswer, mutationBusy, refreshMutationActivity, refreshSideData, requestConfirm, scanRestoredProject, windowsCallReturned]);

  const reviewFinalRemove = useCallback(async (scope: FinalRemoveScope, onlyEntryIds?: number[]) => {
    if (finalRemoveExecutionUnknown) {
      setMutationMessage("Code Hangar is still checking how the last permanent delete ended. Another one can't start yet.");
      return;
    }
    if (!finalRemovePreview && !onlyEntryIds) {
      setMutationMessage(finalRemoveUnavailableReason ?? "Press Refresh to check what can be deleted permanently, then try again.");
      return;
    }
    setMutationMessage("Making sure no other permanent delete is running, then checking this list again…");
    if (await refreshFinalRemovePreview() !== "ready") return;
    setFinalRemovePreviewLoading(true);
    try {
      const scopedPreview = await api.mutationFinalRemovePreview(scope);
      assertFinalRemovePreviewContract(scopedPreview);
      if (Date.parse(scopedPreview.expiresAt) <= Date.now()) {
        throw new Error("This check had already expired. Nothing was deleted. Try again.");
      }
      const allowedGroupIds = scope.kind === "project"
        ? new Set([scope.groupId])
        : scope.kind === "groups"
          ? new Set(scope.groupIds)
          : null;
      if (allowedGroupIds && (
        scopedPreview.projects.some((project) => !allowedGroupIds.has(project.groupId))
        || scopedPreview.objects.some((object) => !allowedGroupIds.has(object.groupId))
      )) {
        throw new Error("The check included items from other projects, so Code Hangar stopped. Nothing was selected for deletion.");
      }
      const onlyTopologyIds = onlyEntryIds
        ? new Set(scopedPreview.objects.filter((object) => onlyEntryIds.includes(object.entryId)).map((object) => object.topologyGroupId))
        : null;
      const heldObjects = scopedPreview.objects.filter((object) => object.lifecycle === "held"
        && (onlyTopologyIds === null || onlyTopologyIds.has(object.topologyGroupId)));
      if (heldObjects.length === 0) {
        setMutationMessage("Nothing from this selection is in the recovery folder any more.");
        return;
      }
      const selectedGroupIds = allowedGroupIds
        ?? new Set(scopedPreview.projects.map((project) => project.groupId));
      const heldMembersByTopology = heldFinalRemoveMembersByTopology(scopedPreview.objects);
      const advertisedEligibleTopologyIds = new Set(scopedPreview.eligibleTopologyGroupIds);
      const advertisedEligibilityIsAtomic = scopedPreview.eligibleTopologyGroupIds.every((topologyGroupId) => {
        const heldMembers = heldMembersByTopology.get(topologyGroupId) ?? [];
        return heldMembers.length > 0
          && heldMembers.every((object) => selectedGroupIds.has(object.groupId) && isExplicitlyEligibleFinalRemoveObject(object));
      });
      const everyNonBlockedObjectIsAdvertised = heldObjects.every((object) => (
        !isExplicitlyEligibleFinalRemoveObject(object) || advertisedEligibleTopologyIds.has(object.topologyGroupId)
      ));
      if (!advertisedEligibilityIsAtomic || !everyNonBlockedObjectIsAdvertised) {
        throw new Error("The check didn't agree about which files must go together, so everything stays in the recovery folder.");
      }
      const candidateTopologyIds = new Set(heldObjects
        .filter((object) => selectedGroupIds.has(object.groupId) && isExplicitlyEligibleFinalRemoveObject(object))
        .map((object) => object.topologyGroupId));
      const safeTopologyIds = scopedPreview.eligibleTopologyGroupIds.filter((topologyGroupId) => {
        if (!candidateTopologyIds.has(topologyGroupId)) return false;
        const heldMembers = heldMembersByTopology.get(topologyGroupId) ?? [];
        return heldMembers.length > 0
          && heldMembers.every((object) => selectedGroupIds.has(object.groupId) && isExplicitlyEligibleFinalRemoveObject(object));
      });
      setMutationMessage(safeTopologyIds.length === 0
        ? "Nothing here can be deleted yet. The reasons are in the list, and everything stays in the recovery folder."
        : "Check the list before you delete anything permanently.");
      setFinalRemoveReview({ preview: scopedPreview, scope, onlyEntryIds });
      setFinalRemoveProgress(null);
      setFinalRemoveResult(null);
      setFinalRemoveError(null);
      setFinalRemoveJobId(null);
      setFinalRemoveBatchId(null);
    } catch (error) {
      setMutationMessage(backendErrorLine(error, "open Delete permanently"));
    } finally {
      setFinalRemovePreviewLoading(false);
    }
  }, [finalRemoveExecutionUnknown, finalRemovePreview, finalRemoveUnavailableReason, refreshFinalRemovePreview]);

  // Settings › Permanent deletes AI apps asked for: the person's review of only those items.
  const reviewAiPurge = useCallback(async (entryIds: number[]) => {
    // A fresh check, so it works even before Recovery was opened.
    let objects = finalRemovePreview?.objects ?? [];
    try {
      objects = (await api.mutationFinalRemovePreview({ kind: "allEligible" })).objects;
    } catch {
      // The review below says what's wrong.
    }
    const groupIds = Array.from(new Set(objects
      .filter((object) => entryIds.includes(object.entryId))
      .map((object) => object.groupId)));
    if (groupIds.length === 0) {
      setMutationMessage("None of these items can be deleted permanently right now. Open Recovery and press Refresh to see why.");
      setStatusText("Nothing to review yet.");
      return;
    }
    void reviewFinalRemove({ kind: "groups", groupIds }, entryIds);
  }, [finalRemovePreview, reviewFinalRemove]);

  const recordFinalRemoveResult = useCallback(async (result: FinalRemoveBatchResult) => {
    if (result.archiveRetained !== true) {
      throw new Error("The permanent delete's result doesn't confirm that safety archives were kept. Check Past actions in Recovery before you do anything else.");
    }
    setFinalRemoveResult(result);
    const unresolved = result.keptObjects + result.failedObjects;
    const statusWords = result.status === "partial"
      ? "partly done"
      : result.status === "cancelled"
        ? "stopped"
        : result.status === "failed" || result.status === "interrupted"
          ? result.status
          : "finished";
    setMutationMessage(result.status === "completed"
      ? `Deleted ${result.deletedObjects} item${result.deletedObjects === 1 ? "" : "s"} permanently from the recovery folder. All safety archives were kept.`
      : result.deletedObjects === 0 && result.failedObjects === 0
      ? `Permanent delete ${statusWords}: nothing was deleted, and ${unresolved} item${unresolved === 1 ? " is" : "s are"} still in the recovery folder. All safety archives were kept.`
      : `Permanent delete ${statusWords}: ${result.deletedObjects} item${result.deletedObjects === 1 ? "" : "s"} deleted, and ${unresolved} ${unresolved === 1 ? "is" : "are"} still in the recovery folder or ${unresolved === 1 ? "needs" : "need"} a look. All safety archives were kept.`);
    setStatusText(`Permanent delete ${statusWords}.`);
    await Promise.all([refreshMutationActivity(), refreshSideData()]);
  }, [refreshMutationActivity, refreshSideData]);

  const runFinalRemoveBatch = useCallback(async (selectedTopologyGroupIds: string[]) => {
    const review = finalRemoveReview;
    if (!review || selectedTopologyGroupIds.length === 0 || finalRemoveExecutionUnknown) return;
    const selectedGroupIds = review.scope.kind === "project"
      ? new Set([review.scope.groupId])
      : review.scope.kind === "groups"
        ? new Set(review.scope.groupIds)
        : new Set(review.preview.projects.map((project) => project.groupId));
    const uniqueTopologyGroupIds = Array.from(new Set(selectedTopologyGroupIds));
    const eligibleTopologyGroupIds = new Set(review.preview.eligibleTopologyGroupIds);
    const heldMembersByTopology = heldFinalRemoveMembersByTopology(review.preview.objects);
    const selectionIsSafe = uniqueTopologyGroupIds.length === selectedTopologyGroupIds.length
      && uniqueTopologyGroupIds.every((topologyGroupId) => {
        if (!eligibleTopologyGroupIds.has(topologyGroupId)) return false;
        const heldMembers = heldMembersByTopology.get(topologyGroupId) ?? [];
        return heldMembers.length > 0
          && heldMembers.every((object) => selectedGroupIds.has(object.groupId) && isExplicitlyEligibleFinalRemoveObject(object));
      });
    if (!selectionIsSafe) {
      setFinalRemoveError("The files that must go together no longer match this check. Nothing was deleted. Close this, press Refresh in Recovery and try again.");
      return;
    }
    const reviewedPreviewExpiry = Date.parse(review.preview.expiresAt);
    if (!Number.isFinite(reviewedPreviewExpiry) || reviewedPreviewExpiry <= Date.now()) {
      setFinalRemoveError("This permanent-delete check is more than 5 minutes old or was already used, so nothing was deleted. Press Check again.");
      return;
    }
    const selectedTopologyIdSet = new Set(uniqueTopologyGroupIds);
    const selectedObjectCount = review.preview.objects.filter((object) => (
      object.lifecycle === "held"
      && isExplicitlyEligibleFinalRemoveObject(object)
      && selectedTopologyIdSet.has(object.topologyGroupId)
    )).length;
    if (!Number.isSafeInteger(review.preview.maxDeleteObjects)
      || review.preview.maxDeleteObjects < 0
      || selectedObjectCount > review.preview.maxDeleteObjects) {
      setFinalRemoveError(
        Number.isSafeInteger(review.preview.maxDeleteObjects) && review.preview.maxDeleteObjects >= 0
          ? `Too many items: this list has ${selectedObjectCount}, but the limit is ${review.preview.maxDeleteObjects} at a time. Nothing was deleted. Delete one project at a time.`
          : "Too many items: Code Hangar didn't get a valid limit. Nothing was deleted."
      );
      return;
    }
    let batchStartInvoked = false;
    let preserveExecutionLock = false;
    setMutationBusy(true);
    setRunningMutation({ label: `Deleting ${selectedObjectCount} ${selectedObjectCount === 1 ? "item" : "items"} permanently`, startedAt: Date.now(), task: "finalRemove" });
    setFinalRemoveError(null);
    setFinalRemoveProgress({
      batchId: "pending",
      phase: review.preview.requiresElevation ? "waitingForUac" : "verifyingArchives",
      total: selectedObjectCount,
      completed: 0,
      currentPath: null
    });
    setMutationMessage("Confirming… Code Hangar deletes only what this check listed, and it won't try an older, less safe way to delete instead.");
    try {
      const confirmation = await api.mutationFinalRemoveConfirm(
        review.preview.previewId,
        review.preview.previewDigest,
        selectedTopologyGroupIds
      );
      if (confirmation.previewId !== review.preview.previewId
        || confirmation.previewDigest !== review.preview.previewDigest
        || !/^[0-9a-f]{64}$/u.test(confirmation.token)
        || !Number.isFinite(Date.parse(confirmation.expiresAt))
        || Date.parse(confirmation.expiresAt) <= Date.now()) {
        throw new Error("final removal confirmation is invalid or expired");
      }
      batchStartInvoked = true;
      const started = await api.mutationFinalRemoveBatchStart({
        previewId: review.preview.previewId,
        previewDigest: review.preview.previewDigest,
        selectedTopologyGroupIds,
        confirmationToken: confirmation.token
      });
      if (!started.jobId || !started.batchId) {
        throw new Error("The permanent delete started without a complete reference, so Code Hangar can't follow it.");
      }
      setFinalRemoveJobId(started.jobId);
      setFinalRemoveBatchId(started.batchId);
      setFinalRemoveProgress((current) => current ? { ...current, batchId: started.batchId } : current);
      setMutationMessage("Deleting permanently… Safety archives stay in place.");

      let completedResult: FinalRemoveBatchResult | null = null;
      // Followed for as long as the batch keeps moving: a large, slow batch is
      // not "unknown". Only three minutes with exactly the same progress stop
      // the following and say Code Hangar can't confirm how it ended.
      const stall = createProgressStallWatch();
      for (;;) {
        const status = await api.mutationFinalRemoveBatchStatus(started.jobId);
        assertFinalRemoveBatchStatus(status, started.batchId);
        setFinalRemoveProgress(status.progress);
        if (status.result) {
          completedResult = status.result;
          break;
        }
        if (stall.observe(finalRemoveProgressSignature(status.progress))) break;
        await new Promise<void>((resolve) => window.setTimeout(resolve, 400));
      }
      if (!completedResult) {
        preserveExecutionLock = true;
        setFinalRemoveExecutionUnknown(true);
        // Keep the last backend-reported phase. A polling timeout proves only
        // that this renderer lost certainty; it does not prove that the durable
        // batch itself entered the backend's `interrupted` state.
        const message = "Code Hangar can't confirm how the permanent delete ended. It may still be running. Don't start it again. Press Refresh in Recovery to check.";
        setFinalRemoveError(message);
        setMutationMessage(message);
        await refreshMutationActivity();
        return;
      }
      await recordFinalRemoveResult(completedResult);
      // The AI apps' requests for what was deleted are closed.
      if (review.onlyEntryIds) {
        await requireConnectorApi().then((connectorApi) => connectorApi.aiPurgeSettle()).catch(() => 0);
        window.dispatchEvent(new Event(AI_REQUESTS_CHANGED_EVENT));
      }
      const refreshOutcome = await refreshFinalRemovePreview();
      preserveExecutionLock = refreshOutcome === "journalBlocked";
    } catch (error) {
      if (batchStartInvoked) {
        preserveExecutionLock = true;
        setFinalRemoveExecutionUnknown(true);
        setFinalRemoveError(`Code Hangar can't confirm how the permanent delete ended: ${presentBackendError(error).reason}. Don't start it again. Press Refresh in Recovery to check.`);
        setMutationMessage("Code Hangar can't confirm how the permanent delete ended. Don't start it again. Recovery still lists your files and past actions.");
        await refreshMutationActivity();
      } else {
        setFinalRemoveError(backendErrorText(error));
        setMutationMessage(backendErrorLine(error, "start the permanent delete", { unchanged: "Nothing was deleted." }));
      }
    } finally {
      if (!preserveExecutionLock) {
        setFinalRemoveExecutionUnknown(false);
        setMutationBusy(false);
        setFinalRemoveJobId(null);
        setFinalRemoveBatchId(null);
      }
    }
  }, [finalRemoveExecutionUnknown, finalRemoveReview, recordFinalRemoveResult, refreshFinalRemovePreview, refreshMutationActivity]);

  const stopFinalRemoveBatch = useCallback(async () => {
    if (!finalRemoveJobId || !finalRemoveBatchId) {
      setMutationMessage("Stop isn't possible for a moment, until the permanent delete has started. No other one can start meanwhile.");
      return;
    }
    try {
      await api.mutationFinalRemoveBatchStop(finalRemoveJobId);
      let status = await api.mutationFinalRemoveBatchStatus(finalRemoveJobId);
      assertFinalRemoveBatchStatus(status, finalRemoveBatchId);
      setFinalRemoveProgress(status.progress);
      if (!finalRemoveExecutionUnknown) {
        // The submitter loop owns terminal reconciliation for an in-session
        // batch. Returning here prevents duplicate history/preview refreshes if
        // Stop happened to race with the terminal status update.
        setMutationMessage(status.result
          ? "Stopped. Code Hangar is checking exactly what was deleted and which safety archives were kept."
          : "Stopping. Code Hangar finishes only the current group of files, which must go together. Everything else stays in the recovery folder, and so do the safety archives.");
        return;
      }
      // A job recovered from the dashboard no longer has the submitter's polling
      // loop. Keep reconciling that exact immutable identity after accepting Stop.
      const stall = createProgressStallWatch();
      stall.observe(finalRemoveProgressSignature(status.progress));
      while (!status.result) {
        await new Promise<void>((resolve) => window.setTimeout(resolve, 400));
        status = await api.mutationFinalRemoveBatchStatus(finalRemoveJobId);
        assertFinalRemoveBatchStatus(status, finalRemoveBatchId);
        setFinalRemoveProgress(status.progress);
        if (!status.result && stall.observe(finalRemoveProgressSignature(status.progress))) break;
      }
      if (status.result) {
        await recordFinalRemoveResult(status.result);
        const refreshOutcome = await refreshFinalRemovePreview();
        if (refreshOutcome !== "journalBlocked") {
          setFinalRemoveExecutionUnknown(false);
          setMutationBusy(false);
          setFinalRemoveJobId(null);
          setFinalRemoveBatchId(null);
        }
      } else {
        setFinalRemoveExecutionUnknown(true);
        setMutationMessage("Stop was requested, but the permanent delete hasn't reported that it ended. Its last known step is shown. Don't start it again.");
      }
    } catch (error) {
      setFinalRemoveExecutionUnknown(true);
      setFinalRemoveError(`${backendErrorLine(error, "confirm the stop")} Code Hangar can't confirm how the permanent delete ended. Don't start it again.`);
      setMutationMessage("Code Hangar can't confirm how the permanent delete ended. Don't start it again. Press Refresh in Recovery to check.");
    }
  }, [finalRemoveBatchId, finalRemoveExecutionUnknown, finalRemoveJobId, recordFinalRemoveResult, refreshFinalRemovePreview]);

  const closeFinalRemoveReview = useCallback(() => {
    if (mutationBusy && finalRemoveJobId && !finalRemoveExecutionUnknown && !finalRemoveResult) return;
    setFinalRemoveReview(null);
    if (finalRemoveExecutionUnknown || mutationBusy) return;
    setFinalRemoveProgress(null);
    setFinalRemoveError(null);
  }, [finalRemoveExecutionUnknown, finalRemoveJobId, finalRemoveResult, mutationBusy]);

  // Review & clean › Delete. The dialog holds its own check,
  // tick and backup; App only keeps the open session across route changes, the
  // last result card and a Remove… hand-off. It never sets mutationBackupId or
  // lastMutationMove, so the moments after a backup or a move never fire for it.
  const reviewDelete = useReviewDelete({
    plan: activeOperationPlan,
    mutationBusy,
    pendingRemovalRef: pendingPostMoveUnregister,
    setPendingRemovalNotice,
    removalOps: {
      blockCatalogRemovalForDrafts,
      removeProjectFromApps,
      unregister: async (pending) => {
        if (pending.rootId != null) await api.rootsUnregister(pending.rootId, pending.notes?.keepNotes ?? true);
        else await api.projectsUnregister(pending.project.id, pending.notes?.keepNotes ?? true);
      },
      clearRemovedProjectWorkspace,
      setRemovalResult,
      setMutationMessage,
      setStatusText,
      describeError: (error) => presentBackendError(error).reason
    },
    setMutationBusy,
    setLastMutationStep,
    setMutationMessage,
    setStatusText,
    refreshAfterDelete: async () => {
      const warnings = await refreshCompletedMutationViews([
        { label: "Recovery history", run: refreshMutationActivity },
        { label: "Sidebar", run: refreshSideData },
        { label: "Project list", run: async () => {
          setProjects(await api.projectsList());
          setProjectsFromCache(false);
        } },
        // An unknown outcome leaves an unfinished action: the start-up check opens for it now.
        { label: "Unfinished actions", run: async () => setRecoveryState(await api.recoveryPending()) }
      ]);
      if (warnings.length > 0) {
        setMutationMessage(`Part of the screen didn't update (${warnings.join("; ")}). The delete itself is recorded and unchanged.`);
      }
    }
  });
  const { armAfterCheck: armDeleteAfterCheck, disarm: disarmDeleteAfterCheck } = reviewDelete;
  // Review & clean › Delete reports its own running state; name it for the close guard.
  const deleteFilesTargetName = reviewDelete.session?.target.name ?? null;
  // A folder outside the projects deletes only after a backup.
  const deleteInTemporaryLook = Boolean(investigation && reviewDelete.session && (() => {
    const root = explorerPathKey(investigation.path);
    const target = explorerPathKey(reviewDelete.session.target.path);
    return target === root || target.startsWith(`${root}\\`);
  })());
  // After a backup, move or delete in a look, its banner stops showing the counts it
  // read before (they come from that reading, which a file action doesn't redo).
  const investigationRootId = investigation?.rootId ?? null;
  const lookActionBusy = mutationBusy || Boolean(reviewDelete.session);
  const lookActionWasBusy = useRef(false);
  const [lookChangedRootId, setLookChangedRootId] = useState<number | null>(null);
  useEffect(() => {
    const wasBusy = lookActionWasBusy.current;
    lookActionWasBusy.current = lookActionBusy;
    if (wasBusy && !lookActionBusy && investigationRootId !== null) setLookChangedRootId(investigationRootId);
  }, [lookActionBusy, investigationRootId]);
  const lookCountsOutdated = investigationRootId !== null && lookChangedRootId === investigationRootId;
  const onDeleteFilesBusyChange = useCallback((busy: boolean, deleteMode: ReviewDeleteMode) => {
    setMutationBusy(busy);
    if (!busy) return;
    const label = deleteFilesTargetName ? `Deleting files from ${deleteFilesTargetName}` : "Deleting files";
    setRunningMutation((current) => current?.label === label && current.deleteMode === deleteMode ? current
      : { label, startedAt: current?.label === label ? current.startedAt : Date.now(), task: "delete", deleteMode });
  }, [deleteFilesTargetName]);
  // The start-up notice names each unfinished delete by the folder its own record names.
  useEffect(() => {
    if (hasInterruptedDelete(recoveryState)) void refreshMutationActivity({ silent: true });
  }, [recoveryState, refreshMutationActivity]);

  // Restore all: one confirmation for the whole group and one Windows question for the
  // exact list, then every file goes through the same non-overwriting restore command
  // as the single Restore button, which checks that file's facts again before it goes back. A conflict skips that file; an unclear answer
  // stops the loop so nothing is retried blindly. The files come from a read-only list
  // of the group on every Recovery page, so the confirmation states the real total.
  const runMutationRestoreAll = useCallback(async (group: RecoveryRestoreAllGroup) => {
    if (mutationBusy) return;
    const scope = mutationRestoreScopeRef.current;
    const isCurrent = () => mutationRestoreScopeRef.current === scope;
    setMutationBusy(true);
    setRunningMutation({ label: `Restoring files from ${group.label}`, startedAt: Date.now(), task: "restoreAll" });
    let restoreSent = false;
    try {
      let listed: MutationRestorableEntries;
      try {
        listed = await api.mutationRestorableEntries(group.scope);
      } catch (error) {
        if (isCurrent()) setMutationMessage(backendErrorLine(error, `list the files from ${group.label} in the recovery folder`, { unchanged: "Nothing changed.", next: "Press Refresh, then try Restore all again." }));
        return;
      }
      if (!isCurrent()) return;
      // The same grouping rule as the Recovery page: a nested project's files are its own group.
      const entries = listed.entries.filter((entry) => group.belongs(entry));
      const total = entries.length;
      if (total === 0) {
        setMutationMessage(`No files from ${group.label} are in the recovery folder any more. Press Refresh to update the list. Nothing changed.`);
        return;
      }
      const files = `${total} ${total === 1 ? "file" : "files"}`;
      const onOtherPages = total > group.shownOnPage
        ? ` This is every file from it in the recovery folder, including ${total - group.shownOnPage} on other pages of Recovery.`
        : "";
      const cutShort = listed.truncated
        ? ` Code Hangar lists at most ${listed.entries.length} files at a time, so run Restore all again afterwards for the rest.`
        : "";
      const confirmed = await requestConfirm(
        `${total === 1 ? `Restore the one file from ${group.label}` : `Restore all ${files} from ${group.label}`}?${onOtherPages}${cutShort}\n\nEach file goes back to where it was, one at a time. If a file is already in its place, Code Hangar skips that file and overwrites nothing. Anything that can't go back stays in the recovery folder, and you'll see which files.`,
        { confirmLabel: `Restore ${files}` }
      );
      if (!isCurrent()) return;
      if (!confirmed) {
        setMutationMessage("Restore cancelled. Nothing changed.");
        return;
      }
      // One Windows question for the whole list, instead of one per file.
      let approval: string;
      try {
        awaitWindowsAnswer("Waiting for your answer in Windows. Nothing is restored until you answer the Windows question.", null);
        approval = await api.mutationRestoreBatchApprove(entries.map((entry) => entry.id)).finally(windowsCallReturned);
      } catch (error) {
        if (isCurrent()) setMutationMessage(backendErrorLine(error, `restore the files from ${group.label}`, { unchanged: "Nothing was restored." }));
        return;
      }
      if (!isCurrent()) return;
      restoreAllStopRef.current = false;
      setRestoreAllResult(null);
      const items: RecoveryRestoreAllItem[] = entries.map((entry) => ({ entryId: entry.id, path: displayLocalPath(entry.originalPath), outcome: "notTried" }));
      const reregistered = new Set<string>();
      const reregisteredRootIds = new Set<number>();
      let ended: "stop" | "left" | "problem" | null = null;
      let dispatchedAny = false;
      for (const [index, item] of items.entries()) {
        if (restoreAllStopRef.current) { ended = "stop"; break; }
        if (!isCurrent()) { ended = "left"; break; }
        setRestoreAllProgress((current) => ({ label: group.label, done: index, total, stopping: current?.stopping ?? false }));
        try {
          dispatchedAny = true;
          restoreSent = true;
          const result = await api.mutationRestoreStart(item.entryId, approval);
          if (result.outcome === "conflict") {
            item.outcome = "conflict";
            item.detail = result.conflictPath && result.conflictPath !== result.originalPath ? `A file was already at ${displayLocalPath(result.conflictPath)}.` : null;
          } else {
            item.outcome = "restored";
            item.path = result.restoredPath ? displayLocalPath(result.restoredPath) : item.path;
            if (result.reregisteredPath) reregistered.add(displayLocalPath(result.reregisteredPath));
            if (result.reregisteredPath && typeof result.reregisteredRootId === "number") reregisteredRootIds.add(result.reregisteredRootId);
          }
        } catch (error) {
          item.outcome = "unknown";
          item.detail = error instanceof Error ? error.message : String(error);
          ended = "problem";
          break;
        }
      }
      setRestoreAllProgress(null);
      const restored = items.filter((item) => item.outcome === "restored").length;
      // Review & clean no longer says the moved files are all in the recovery folder.
      if (restored > 0) setLastMutationMove(null);
      const conflicts = items.filter((item) => item.outcome === "conflict").length;
      const untouched = items.filter((item) => item.outcome === "notTried").length;
      const unknown = items.find((item) => item.outcome === "unknown");
      const notStarted = items.find((item) => item.outcome === "notStarted");
      const parts = [restored === total
        ? `Restored all ${total} files from ${group.label}.`
        : `Restored ${restored} of ${total} files from ${group.label}.`];
      if (untouched > 0) {
        const files = `${untouched} ${untouched === 1 ? "file wasn't" : "files weren't"} started`;
        parts.push(ended === "stop"
          ? `You stopped it, so ${files}.`
          : ended === "left"
            ? `It stopped because you switched to another screen or project, so ${files}.`
            : `Code Hangar stopped there, so ${files}.`);
      }
      // Keep the group result after later restores. Live scan and refresh updates belong in the notification.
      const summary = parts.join(" ");
      if (reregistered.size > 0) parts.push(`${Array.from(reregistered).join(", ")} ${reregistered.size === 1 ? "is" : "are"} back in your projects.`);
      // Scan once every file is back, not after the first one: a scan mid-restore
      // would read a half-restored folder.
      if (reregisteredRootIds.size > 0) parts.push(restoredProjectScanNote(await scanRestoredProject(Array.from(reregisteredRootIds)), reregisteredRootIds.size));
      if (conflicts > 0) parts.push(`${conflicts} ${conflicts === 1 ? "wasn't" : "weren't"} restored because a file was already in ${conflicts === 1 ? "its" : "their"} place; nothing was overwritten.`);
      if (unknown) parts.push(`Code Hangar can't confirm what happened to ${unknown.path}: ${presentBackendMessage(unknown.detail ?? "").reason}. Press Refresh and check it before you try again.`);
      if (notStarted) parts.push(`The restore of ${notStarted.path} didn't start: ${presentBackendMessage(notStarted.detail ?? "").reason}.`);
      if (conflicts + untouched + (notStarted ? 1 : 0) > 0) {
        parts.push(unknown ? "The other files that weren't restored were left in the recovery folder." : "Files that weren't restored were left in the recovery folder.");
      }
      const warnings = dispatchedAny ? await refreshCompletedMutationViews([
        { label: "Recovery list", run: async () => {
          if (!(await refreshMutationActivity({ silent: true }))) throw new Error("it didn't reload");
        } },
        { label: "project list", run: async () => {
          const loaded = await api.projectsList();
          setProjects(loaded);
          setProjectsFromCache(false);
        } },
        { label: "sidebar", run: refreshSideData }
      ]) : [];
      const message = `${parts.join(" ")}${warnings.length ? ` The screen didn't fully refresh (${warnings.join("; ")}). Press Refresh; don't restore these files again.` : ""}`;
      // Each file's row keeps its latest result after this card is closed. A file that
      // wasn't started keeps an earlier result, if it had one.
      setRestoreRowOutcomes((current) => {
        const next = new Map(current);
        for (const item of items) {
          if (item.outcome === "restored") next.delete(item.entryId);
          else if (item.outcome !== "notTried" || !next.has(item.entryId)) next.set(item.entryId, item.outcome);
        }
        return next;
      });
      setRestoreAllResult({ label: group.label, total, summary, items });
      if (isCurrent()) setMutationMessage(message);
      else setStatusText(message);
    } finally {
      restoreAllStopRef.current = false;
      setRestoreAllProgress(null);
      setMutationBusy(false);
      if (restoreSent) afterRestoreSent();
    }
  }, [afterRestoreSent, awaitWindowsAnswer, mutationBusy, refreshMutationActivity, refreshSideData, requestConfirm, scanRestoredProject, windowsCallReturned]);

  const stopRestoreAll = useCallback(() => {
    restoreAllStopRef.current = true;
    setRestoreAllProgress((current) => current ? { ...current, stopping: true } : current);
  }, []);

  useEffect(() => {
    setMutationLockInspection(null);
  }, [preview?.path]);

  const inspectCurrentFileLock = useCallback(async () => {
    if (!preview?.path) return;
    setMutationLockLoading(true);
    try {
      const inspection = await api.mutationLockInspectPath(preview.path);
      setMutationLockInspection(inspection);
      setStatusText(inspection.state === "free" ? `${preview.displayName} isn't locked by another program right now.`
        : inspection.state === "locked" ? `${preview.displayName} seems to be in use by another program.`
        : inspection.state === "missing" ? `${preview.displayName} wasn't found on disk.`
        : inspection.state === "unavailable" ? `This version of Code Hangar can't check whether ${preview.displayName} is in use.`
        : `${preview.displayName}: ${inspection.state}.`);
    } catch (error) {
      setMutationLockInspection({ path: preview.path, state: "unavailable" });
      setStatusText(backendErrorLine(error, `check whether ${preview.displayName} is in use`));
    } finally {
      setMutationLockLoading(false);
    }
  }, [preview]);

  const resolveRecovery = useCallback(async (decision: RecoveryResolveDecision) => {
    setRecoveryResolving(decision);
    try {
      const result = await api.recoveryResolve(decision);
      if (decision === "rollback") setRecycleCheckedOnce(true);
      const refreshed = await api.recoveryPending();
      setRecoveryState(refreshed);
      setRecoveryFrozen(false);
      if (result.recoveredOperations === 0 && result.rolledBackItems === 0) {
        // A delete is only checked, never undone: the result says what was found.
        setStatusText(result.message);
        if (/^Checked:/u.test(result.message)) {
          showMoment({ tone: "info", title: "Checked the unfinished action", detail: result.message, durationMs: 20000 });
        }
      } else {
        setStatusText(`${result.message} (${result.recoveredOperations} unfinished action${result.recoveredOperations === 1 ? "" : "s"} undone, ${result.rolledBackItems} file${result.rolledBackItems === 1 ? "" : "s"} put back.)`);
      }
      setBackgroundStatus(refreshed.pending ? "Some unfinished actions still need your decision." : null);
      void refreshSideData();
      void refreshMutationActivity();
    } catch (error) {
      setStatusText(backendErrorLine(error, "undo the unfinished action"));
    } finally {
      setRecoveryResolving(null);
    }
  }, [refreshMutationActivity, refreshSideData, showMoment]);

  const freezeRecovery = useCallback(() => {
    setRecoveryFrozen(true);
    setStatusText("Decided later. You can keep browsing, but back up, move, restore and delete stay off until you decide.");
    setBackgroundStatus("An earlier action is waiting for your decision.");
  }, []);

  useEffect(() => {
    setDocumentSearchError(null);
  }, [documentKind, documentLimit, documentNameFilter, documentPathFilter, documentProjectInput, documentQuery, documentScope, selectedProjectId]);

  useEffect(() => {
    setOrphanSearchError(null);
  }, [lostKeyword, lostSignals, lostStalePreset, orphanAssetKind, orphanCustomMiB, orphanIncludePartial, orphanMinConfidence, orphanMinPreset, orphanMode, orphanScope, selectedProjectId]);

  useEffect(() => {
    setDuplicateSearchError(null);
  }, [duplicateCustomMiB, duplicateFileKind, duplicateLimit, duplicateMinPreset, duplicateScope, preview?.nodeId, selectedProjectId]);

  const runDocumentSearch = useCallback(async (overrides?: {
    scope?: DocumentSearchScope;
    kind?: "context" | "markdown" | "all";
    clearAdvanced?: boolean;
  }) => {
    const searchSeq = documentSearchSeq.current + 1;
    documentSearchSeq.current = searchSeq;
    const effectiveScope = overrides?.scope ?? documentScope;
    const effectiveKind = overrides?.kind ?? documentKind;
    const effectivePathFilter = overrides?.clearAdvanced ? "" : documentPathFilter;
    const effectiveNameFilter = overrides?.clearAdvanced ? "" : documentNameFilter;
    const effectiveProjectId = effectiveScope === "current"
      ? currentDocumentProjectAvailable ? selectedProjectId : null
      : effectiveScope === "project" && documentProjectResolution.kind === "resolved"
        ? documentProjectResolution.project.id
        : null;
    const effectiveCriteria = documentSearchCriteriaKey({
      query: documentQuery,
      scope: effectiveScope,
      projectId: effectiveProjectId,
      indexedKind: effectiveKind,
      pathFilter: effectivePathFilter,
      nameFilter: effectiveNameFilter,
      limit: documentLimit,
      includeFixtureProjects: demosVisible,
      level: documentSearchLevel,
      includeGenerated: deepSearchIncludeGenerated
    });
    // Results stay available when the person returns. Progress and failures belong
    // in the status bar only while this form and these criteria are on screen.
    const showSearchStatus = (message: string) => {
      if (visibleDocumentSearchCriteriaRef.current === effectiveCriteria) setStatusText(message);
    };
    setCodeSearchNote(null);
    setCodeSearchTruncated(false);
    // A docs-only search stops a code search still running; a new code search stops it by itself.
    if (!documentIncludeCode && codeSearching) void api.searchCodeCancel().catch(() => undefined);
    setCodeSearching(false);
    // Any new search ends a deep search still running (its results belong to the old words).
    if (deepSearchJob.current) {
      void api.deepSearchCancel(deepSearchJob.current).catch(() => undefined);
      deepSearchJob.current = null;
    }
    setDeepSearching(false);
    setDeepSearchStatus(null);
    setDeepSearchNote(null);
    let visibleHits: DocumentHit[] = [];
    if (documentQuery.trim().length < 2) {
      setDocumentSearching(false);
      setDocumentHits([]);
      setDocumentSearchRan(false);
      setDocumentSearchCriteria(effectiveCriteria);
      setDocumentSearchTruncated(false);
      setDocumentSearchDuration(0);
      setDocumentSearchError("Type at least two characters to search inside files.");
      setStatusText("Type at least two characters to search inside files.");
      return;
    }
    if (effectiveScope === "current" && !currentDocumentProjectAvailable) {
      setDocumentSearching(false);
      setDocumentHits([]);
      setDocumentSearchRan(false);
      setDocumentSearchCriteria(effectiveCriteria);
      setDocumentSearchTruncated(false);
      setDocumentSearchDuration(null);
      setDocumentSearchError("Pick a project in the sidebar, or set Where to search to All projects.");
      setStatusText("Pick a project in the sidebar, or set Where to search to All projects.");
      return;
    }
    if (effectiveScope === "project" && documentProjectResolution.kind !== "resolved") {
      const reason = projectPickerInputStatus(documentProjectResolution)
        ?? "Type one project's exact name or folder first.";
      setDocumentSearching(false);
      setDocumentHits([]);
      setDocumentSearchRan(false);
      setDocumentSearchCriteria(effectiveCriteria);
      setDocumentSearchTruncated(false);
      setDocumentSearchDuration(null);
      setDocumentSearchError(reason);
      setStatusText(reason);
      return;
    }
    setDocumentHits([]);
    setDocumentSearchTruncated(false);
    setDocumentSearchDuration(null);
    setDocumentSearchError(null);
    setDocumentSearching(true);
    setDocumentSearchRan(true);
    setDocumentSearchCriteria(effectiveCriteria);
    await yieldToUi();
    try {
      const result = await api.searchDocuments({
        query: documentQuery,
        projectId: effectiveProjectId,
        indexedKind: effectiveKind,
        pathFilter: effectivePathFilter,
        nameFilter: effectiveNameFilter,
        limit: documentLimit,
        includeFixtureProjects: demosVisible,
        performanceMode
      });
      if (searchSeq !== documentSearchSeq.current) return;
      visibleHits = result.hits;
      setDocumentHits(visibleHits);
      setDocumentSearchTruncated(result.truncated);
      setDocumentSearchDuration(result.durationMs);
      showSearchStatus(`Search inside files found ${result.hits.length}${result.truncated ? "+" : ""} file${result.hits.length === 1 && !result.truncated ? "" : "s"}.`);
      if (result.truncated && visibleHits.length >= documentLimit) return;
    } catch (error) {
      if (searchSeq !== documentSearchSeq.current) return;
      const message = backendErrorLine(error, "search inside files");
      setDocumentSearchRan(false);
      setDocumentSearchError(message);
      showSearchStatus(message);
      return;
    } finally {
      if (searchSeq === documentSearchSeq.current) setDocumentSearching(false);
    }
    if (searchSeq !== documentSearchSeq.current || documentSearchLevel === "docs") return;
    // Indexed results are ready. Load the live-result handling only for the deeper levels.
    const results = await import("./liveSearchResults").catch((error: unknown) => {
      if (searchSeq === documentSearchSeq.current) showSearchStatus(backendErrorLine(error, "load the live search results"));
      return null;
    });
    if (!results || searchSeq !== documentSearchSeq.current) return;
    // Include code: the docs show first; code files are read live, then added below them.
    if (documentIncludeCode) {
    setCodeSearching(true);
    try {
      const code = await api.searchCode({
        query: documentQuery,
        projectId: effectiveProjectId,
        pathFilter: effectivePathFilter,
        nameFilter: effectiveNameFilter,
        limit: documentLimit
      });
      if (searchSeq !== documentSearchSeq.current) return;
      const merged = results.appendSearchHits(visibleHits, code.hits.map((hit) => ({ ...hit, kind: "code" })), documentLimit);
      const added = merged.hits.length - visibleHits.length;
      const truncated = merged.truncated || code.truncated;
      visibleHits = merged.hits;
      setDocumentHits(visibleHits);
      setCodeSearchTruncated(truncated);
      const notRead = codeFilesNotReadNote({
        truncated, shown: visibleHits.length, limit: documentLimit, level: documentSearchLevel, oneProject: effectiveProjectId !== null, folder: effectivePathFilter
      });
      showSearchStatus(notRead ?? (truncated && visibleHits.length >= documentLimit
        ? `Showing the first ${visibleHits.length} search results.`
        : `Search inside files found ${added} code file${added === 1 ? "" : "s"} too.`));
      if (truncated && visibleHits.length >= documentLimit) return;
    } catch (error) {
      if (searchSeq !== documentSearchSeq.current) return;
      const stopped = String(error instanceof Error ? error.message : error).includes("operation cancelled");
      const note = stopped
        ? "You stopped the code search. The docs found are still shown."
        : backendErrorLine(error, "search the code files");
      setCodeSearchNote(note);
      showSearchStatus(note);
    } finally {
      if (searchSeq === documentSearchSeq.current) setCodeSearching(false);
    }
    }
    if (searchSeq !== documentSearchSeq.current) return;
    if (documentSearchLevel !== "conversations" && documentSearchLevel !== "everything") return;
    // The deep levels run in the background: results arrive while the person keeps working.
    setDeepSearching(true);
    let jobId: string;
    try {
      jobId = await api.deepSearchStart({
        query: documentQuery,
        projectId: effectiveProjectId,
        everything: documentSearchLevel === "everything",
        includeGenerated: deepSearchIncludeGenerated,
        pathFilter: effectivePathFilter,
        nameFilter: effectiveNameFilter
      });
    } catch (error) {
      if (searchSeq === documentSearchSeq.current) {
        setDeepSearching(false);
        setDeepSearchNote(backendErrorLine(error, "search more deeply"));
      }
      return;
    }
    if (searchSeq !== documentSearchSeq.current) {
      void api.deepSearchCancel(jobId).catch(() => undefined);
      return;
    }
    deepSearchJob.current = jobId;
    await results.followDeepSearch(jobId, visibleHits, documentLimit, {
      isCurrent: () => searchSeq === documentSearchSeq.current && deepSearchJob.current === jobId,
      onHits: setDocumentHits,
      onStatus: setDeepSearchStatus,
      onNote: setDeepSearchNote,
      onMessage: showSearchStatus
    });
    if (deepSearchJob.current === jobId) deepSearchJob.current = null;
    if (searchSeq === documentSearchSeq.current) setDeepSearching(false);
  }, [codeSearching, currentDocumentProjectAvailable, deepSearchIncludeGenerated, demosVisible, documentIncludeCode, documentSearchLevel, documentKind, documentLimit, documentNameFilter, documentPathFilter, documentProjectResolution, documentQuery, documentScope, performanceMode, selectedProjectId]);

  const startInventoryForRoots = useCallback(async (rootIds: number[]) => {
    if (rootIds.length === 0) return null;
    const jobId = await api.scanStart(rootIds, performanceMode);
    const status = await api.scanStatus(jobId);
    setScanStatus(status);
    return status;
  }, [performanceMode, setScanStatus]);

  const markSessionInventoryNeedsRefresh = useCallback(() => {
    setSessionInventoryState((current) => current === "restoring" || current === "unavailable" ? "unavailable" : "cached");
    setSessionInventoryError(null);
  }, []);

  const markDiscoveryCandidatesRegistered = useCallback((paths: ReadonlySet<string>, loadedProjects: ProjectSummary[] = []) => {
    setProjectDiscoveryReport((current) => current ? {
      ...current,
      candidates: current.candidates.map((item) => paths.has(item.path) ? {
        ...item,
        alreadyRegistered: true,
        existingProjectId: loadedProjects.find((project) => project.path === item.path)?.id ?? item.existingProjectId ?? null,
        sourceKinds: Array.from(new Set([...item.sourceKinds, "code_hangar_registered"])),
        signals: [
          ...item.signals.filter((signal) => signal.kind !== "already_registered"),
          {
            kind: "already_registered",
            label: "Added to Code Hangar",
            detail: null,
            confidence: "High"
          }
        ]
      } : item)
    } : current);
  }, []);

  const runProjectDiscovery = useCallback(async (
    limit = 100,
    kind: "projects" | "sessions" = "projects",
    includeTechnicalCandidates = false
  ) => {
    discoveryHasUserRequestRef.current = true;
    setProjectDiscoveryLoading(true);
    setProjectDiscoveryError(null);
    if (kind === "sessions") {
      setSessionInventoryRefreshing(true);
      setSessionInventoryError(null);
      setSessionInventoryState((current) => current === "unavailable" ? "restoring" : current);
    }
    setStatusText(kind === "sessions" ? "Finding AI conversations on this PC…" : "Finding projects on this PC…");
    await yieldToUi();
    try {
      // The dedicated Sessions action is the complete conversation inventory:
      // include loose conversations and autonomous-agent chats (Hermes,
      // OpenClaw, NemoClaw) instead of silently applying the narrower project
      // discovery defaults. A zero limit keeps every bounded local result.
      const result = await api.projectDiscoveryReport(
        kind === "sessions" ? 0 : limit,
        kind === "sessions",
        kind === "sessions",
        includeTechnicalCandidates
      );
      setProjectDiscoveryReport(result);
      // Only "Find Sessions" refreshes the sidebar's session inventory.
      if (kind === "sessions") {
        setSessionInventory(result.sessions);
        setSessionInventoryState(sessionInventoryReportState(result));
        setSessionInventoryError(null);
        persistInventoryIncludeOptions(true, true);
      }
      setStatusText(kind === "sessions"
        ? `Found ${result.totalSessions} AI conversation${result.totalSessions === 1 ? "" : "s"}, including agent chats and ones without a project.`
        : `Found ${result.totalCandidates} project${result.totalCandidates === 1 ? "" : "s"} in total and ${result.totalSessions} AI conversation${result.totalSessions === 1 ? "" : "s"}. Nothing was added.`);
    } catch (error) {
      const reason = presentBackendError(error).reason;
      setProjectDiscoveryError(reason);
      if (kind === "sessions") {
        setSessionInventoryState((current) => current === "fresh" || current === "partial" || current === "cached" ? "cached" : "unavailable");
        setSessionInventoryError(reason);
      }
      setStatusText(backendErrorLine(error, kind === "sessions" ? "find AI conversations" : "finish looking for projects"));
    } finally {
      if (kind === "sessions") setSessionInventoryRefreshing(false);
      setProjectDiscoveryLoading(false);
    }
  }, []);

  const addDiscoveryCandidateAsRoot = useCallback(async (candidate: ProjectDiscoveryCandidate) => {
    if (candidate.alreadyRegistered) {
      setStatusText(`${candidate.displayName} is already in Code Hangar.`);
      return;
    }
    if (candidate.overlapKind !== "none") {
      setStatusText(`${candidate.displayName} is inside, or contains, a project folder you already added, so it can't be added separately.`);
      return;
    }
    try {
      const root = await api.rootsAdd(candidate.path);
      markSessionInventoryNeedsRefresh();
      const addedPaths = new Set([candidate.path]);
      markDiscoveryCandidatesRegistered(addedPaths);
      setRecentlyAddedCandidatePaths((current) => new Set([...current, ...addedPaths]));
      setRoots((current) => current.some((item) => item.id === root.id) ? current : [...current, root]);
      let inventoryMessage = "Scanning started.";
      try {
        const status = await startInventoryForRoots([root.id]);
        inventoryMessage = status?.message ?? inventoryMessage;
      } catch (error) {
        inventoryMessage = backendErrorLine(error, "start the scan");
      }
      const listTicket = projectListOrderRef.current.issue();
      let loadedProjects: ProjectSummary[];
      try {
        loadedProjects = await api.projectsListLite();
      } catch (error) {
        setStatusText(`${candidate.displayName} was added. ${inventoryMessage} The project list couldn't refresh yet: ${presentBackendError(error).reason}.`);
        void refreshSideData();
        return;
      }
      // Read right after the scan started: a list read after the scan ended may
      // already be on screen, and this older one must not replace it.
      if (projectListOrderRef.current.accept(listTicket)) {
        setProjects(loadedProjects);
        setProjectsFromCache(false);
      }
      markDiscoveryCandidatesRegistered(addedPaths, loadedProjects);
      setStatusText(`Added ${candidate.displayName} to Code Hangar. ${inventoryMessage}`);
      void refreshSideData();
    } catch (error) {
      setStatusText(backendErrorLine(error, "add this project"));
    }
  }, [markDiscoveryCandidatesRegistered, markSessionInventoryNeedsRefresh, refreshSideData, startInventoryForRoots]);

  const addVisibleDiscoveryCandidatesAsRoots = useCallback(async (candidates: ProjectDiscoveryCandidate[]) => {
    const addable = candidates.filter((candidate) => !candidate.alreadyRegistered && candidate.overlapKind === "none");
    if (addable.length === 0) {
      setStatusText("Nothing here can be added. Projects already in Code Hangar, and folders inside or around them, are skipped.");
      return;
    }
    const addedPaths = new Set<string>();
    const addedRoots: typeof roots = [];
    const failedCandidates: string[] = [];
    try {
      for (const candidate of addable) {
        try {
          const root = await api.rootsAdd(candidate.path);
          addedPaths.add(candidate.path);
          addedRoots.push(root);
        } catch {
          failedCandidates.push(candidate.displayName);
        }
      }
      if (addedRoots.length === 0) {
        setStatusText(`Couldn't add ${addable.length === 1 ? "this project" : "any of these projects"}. Check that the folders still exist and you can open them, then try again.`);
        return;
      }
      markSessionInventoryNeedsRefresh();
      markDiscoveryCandidatesRegistered(addedPaths);
      setRecentlyAddedCandidatePaths((current) => new Set([...current, ...addedPaths]));
      setRoots((current) => {
        const known = new Set(current.map((root) => root.id));
        const next = [...current];
        for (const root of addedRoots) {
          if (!known.has(root.id)) next.push(root);
        }
        return next;
      });
      let inventoryMessage = "Scanning started.";
      try {
        const status = await startInventoryForRoots(addedRoots.map((root) => root.id));
        inventoryMessage = status?.message ?? inventoryMessage;
      } catch (error) {
        inventoryMessage = backendErrorLine(error, "start the scan");
      }
      const listTicket = projectListOrderRef.current.issue();
      let loadedProjects: ProjectSummary[];
      try {
        loadedProjects = await api.projectsListLite();
      } catch (error) {
        setStatusText(`Added ${addedPaths.size} project${addedPaths.size === 1 ? "" : "s"}. ${inventoryMessage} The project list couldn't refresh yet: ${presentBackendError(error).reason}.`);
        void refreshSideData();
        return;
      }
      // Read right after the scan started: a list read after the scan ended may
      // already be on screen, and this older one must not replace it.
      if (projectListOrderRef.current.accept(listTicket)) {
        setProjects(loadedProjects);
        setProjectsFromCache(false);
      }
      markDiscoveryCandidatesRegistered(addedPaths, loadedProjects);
      const failureNote = failedCandidates.length > 0
        ? ` ${failedCandidates.length} couldn't be added.`
        : "";
      setStatusText(`Added ${addedPaths.size} project${addedPaths.size === 1 ? "" : "s"} to Code Hangar. ${inventoryMessage}${failureNote}`);
      void refreshSideData();
    } catch (error) {
      setStatusText(backendErrorLine(error, "add these projects"));
    }
  }, [markDiscoveryCandidatesRegistered, markSessionInventoryNeedsRefresh, refreshSideData, startInventoryForRoots]);

  const stopOrphanAssetSearch = useCallback((announce: boolean) => {
    const active = orphanAssetSearch.current;
    if (!active) return;
    orphanAssetSearch.current = null;
    orphanSearchSeq.current += 1;
    active.controller.abort();
    setOrphanLoading(false);
    if (announce) setStatusText("You stopped the search. Nothing changed.");
  }, []);

  // This view owns its search. Leaving it or changing filters stops the old database read.
  useEffect(() => {
    const active = orphanAssetSearch.current;
    if (active && (primaryView !== "discover" || rightPaneView !== "orphans" || orphanMode !== "assets" || active.criteria !== currentOrphanSearchCriteria)) {
      stopOrphanAssetSearch(false);
    }
  }, [currentOrphanSearchCriteria, orphanMode, primaryView, rightPaneView, stopOrphanAssetSearch]);

  const runOrphanSearch = useCallback(async () => {
    if (orphanScope === "current" && selectedProjectId == null) {
      setOrphanSearchError("Pick a project in the sidebar, or set Where to search to All projects.");
      setStatusText("Pick a project in the sidebar, or set Where to search to All projects.");
      return;
    }
    stopOrphanAssetSearch(false);
    const controller = orphanMode === "assets" ? new AbortController() : null;
    if (controller) orphanAssetSearch.current = { criteria: currentOrphanSearchCriteria, controller };
    const searchSeq = orphanSearchSeq.current + 1;
    orphanSearchSeq.current = searchSeq;
    setOrphanSearchError(null);
    if (orphanMode === "lost") {
      setLostProjectCandidates(null);
      setLostSearchCriteria(currentOrphanSearchCriteria);
    } else {
      setOrphanCandidates(null);
      setAssetSearchCriteria(currentOrphanSearchCriteria);
    }
    setOrphanActiveSearchCriteria(currentOrphanSearchCriteria);
    setOrphanLoading(true);
    await yieldToUi();
    try {
      if (controller?.signal.aborted) return;
      const projectId = orphanScope === "current" ? selectedProjectId : null;
      const minSizeBytes = sizePresetToBytes(orphanMinPreset, orphanCustomMiB);
      if (orphanMode === "lost") {
        const result = await api.lostProjectCandidates({
          minSizeBytes,
          projectId,
          stalePreset: lostStalePreset,
          signals: lostSignals,
          keyword: lostKeyword,
          includePartial: orphanIncludePartial,
          limit: 50,
          includeFixtureProjects: demosVisible,
          performanceMode
        });
        if (searchSeq !== orphanSearchSeq.current) return;
        setLostProjectCandidates(result);
        setStatusText(result.total > result.candidates.length
          ? `Forgotten projects: found ${result.total}, showing the first ${result.candidates.length}.`
          : `Forgotten projects: found ${result.total}.`);
      } else {
        const result = await api.orphanAssetCandidates({
          minSizeBytes,
          projectId,
          assetKind: orphanAssetKind,
          minConfidence: orphanMinConfidence,
          includePartial: orphanIncludePartial,
          limit: 50,
          includeFixtureProjects: demosVisible,
          performanceMode
        }, controller?.signal);
        if (searchSeq !== orphanSearchSeq.current) return;
        setOrphanCandidates(result);
        const notChecked = result.projectsNotChecked ?? 0;
        setStatusText((result.total > result.candidates.length
          ? `Files with no known links: found ${result.total}, showing the first ${result.candidates.length}.`
          : `Files with no known links: found ${result.total}.`)
          + (notChecked > 0 ? ` ${notChecked === 1 ? "1 project wasn't" : `${notChecked} projects weren't`} checked.` : ""));
      }
    } catch (error) {
      if (searchSeq !== orphanSearchSeq.current) return;
      const message = backendErrorLine(error, "finish the search");
      setOrphanSearchError(message);
      setStatusText(message);
    } finally {
      if (orphanAssetSearch.current?.controller === controller) orphanAssetSearch.current = null;
      if (searchSeq === orphanSearchSeq.current) setOrphanLoading(false);
    }
  }, [currentOrphanSearchCriteria, demosVisible, lostKeyword, lostSignals, lostStalePreset, orphanAssetKind, orphanCustomMiB, orphanIncludePartial, orphanMinConfidence, orphanMinPreset, orphanMode, orphanScope, performanceMode, selectedProjectId, stopOrphanAssetSearch]);

  // Run the orphan search once after a programmatic jump (e.g. "View orphans for
  // this project") has updated scope/mode/project in the same render batch.
  useEffect(() => {
    if (orphanAutoRunSeq > 0) {
      void runOrphanSearch();
    }
    // Intentionally keyed only on the trigger; runOrphanSearch captures fresh filters.
  }, [orphanAutoRunSeq]); // eslint-disable-line react-hooks/exhaustive-deps

  const toggleLostSignal = useCallback((signal: string) => {
    setLostSignals((current) => current.includes(signal)
      ? current.filter((item) => item !== signal)
      : [...current, signal]);
  }, []);

  const saveLostPreset = useCallback(() => {
    if (!lostPresetsReady) {
      setStatusText("Wait until Code Hangar has read the encrypted saved filters before saving.");
      return;
    }
    const name = lostPresetName.trim();
    if (!name) {
      setStatusText("Name these filters before saving them.");
      return;
    }
    const preset: LostPreset = {
      name,
      stalePreset: lostStalePreset,
      signals: lostSignals,
      keyword: lostKeyword,
      minPreset: lostMinPreset,
      customMiB: lostCustomMiB,
      includePartial: orphanIncludePartial
    };
    const next = [preset, ...savedLostPresetsRef.current.filter((item) => item.name !== name)].slice(0, 12);
    savedLostPresetsRef.current = next;
    lostPresetSaveGenerationRef.current += 1;
    setSavedLostPresets(next);
    setLostPresetName("");
    setStatusText(`Saving filters "${name}" in the encrypted project list…`);
    void persistLostPresets(JSON.stringify(next)).then(() => {
      clearLegacyLostPresets(window.localStorage);
      setStatusText(`Saved filters "${name}" on this PC.`);
    }).catch(() => {
      setStatusText(`Couldn't keep filters "${name}" for next time. They're available until Code Hangar closes.`);
    });
  }, [lostCustomMiB, lostKeyword, lostMinPreset, lostPresetName, lostPresetsReady, lostSignals, lostStalePreset, orphanIncludePartial, persistLostPresets]);

  const applyLostPreset = useCallback((name: string) => {
    const preset = savedLostPresets.find((item) => item.name === name);
    if (!preset) return;
    setLostStalePreset(preset.stalePreset);
    setLostSignals(preset.signals);
    setLostKeyword(preset.keyword);
    setLostMinPreset(preset.minPreset);
    setLostCustomMiB(preset.customMiB);
    setOrphanIncludePartial(preset.includePartial);
    setStatusText(`Using saved filters "${name}".`);
  }, [savedLostPresets]);

  const loadDuplicateCandidates = useCallback(async (overrides: DuplicateSearchOverrides = {}) => {
    const scope = overrides.scope ?? duplicateScope;
    const currentFileNodeId = overrides.currentFileNodeId ?? preview?.nodeId ?? null;
    const minPreset = overrides.minPreset ?? duplicateMinPreset;
    const customMiB = overrides.customMiB ?? duplicateCustomMiB;
    const fileKind = overrides.fileKind ?? duplicateFileKind;
    const limit = overrides.limit ?? duplicateLimit;
    if (scope === "current" && selectedProjectId == null) {
      setDuplicateSearchError("Pick a project in the sidebar, or set Where to search to All projects.");
      setStatusText("Pick a project in the sidebar, or set Where to search to All projects.");
      return;
    }
    if (scope === "file" && !currentFileNodeId) {
      setDuplicateSearchError("Open a file first, or choose another place under Where to search.");
      setStatusText("Open a file first, or choose another place under Where to search.");
      return;
    }
    const searchSeq = duplicateSearchSeq.current + 1;
    duplicateSearchSeq.current = searchSeq;
    const searchCriteria = duplicateSearchCriteriaKey({
      scope,
      projectId: selectedProjectId,
      currentFileNodeId,
      minPreset,
      customMiB,
      fileKind,
      limit,
      includeFixtureProjects: demosVisible
    });
    setDuplicateSearchError(null);
    setDuplicateCandidates(null);
    setDuplicateLoading(true);
    setDuplicateHasRun(true);
    setDuplicateSearchCriteria(searchCriteria);
    setDuplicateConfirmState((current) => retainRunningDuplicateConfirmations(current));
    await yieldToUi();
    try {
      const result = await api.duplicateCandidates({
        minSizeBytes: sizePresetToBytes(minPreset, customMiB),
        projectId: scope === "current" ? selectedProjectId : null,
        fileKind,
        currentFileNodeId: scope === "file" ? currentFileNodeId : null,
        limit,
        includeFixtureProjects: demosVisible,
        performanceMode
      });
      if (searchSeq !== duplicateSearchSeq.current) return;
      setDuplicateCandidates(result);
      const shown = result.groups.length;
      setStatusText(result.total > shown
        ? `Found ${result.total} groups of possible duplicates; showing the first ${shown}.`
        : `Found ${shown} group${shown === 1 ? "" : "s"} of possible duplicates.`);
    } catch (error) {
      if (searchSeq !== duplicateSearchSeq.current) return;
      const message = backendErrorLine(error, "finish looking for duplicates");
      setDuplicateSearchError(message);
      setStatusText(message);
    } finally {
      if (searchSeq === duplicateSearchSeq.current) setDuplicateLoading(false);
    }
  }, [demosVisible, duplicateCustomMiB, duplicateFileKind, duplicateLimit, duplicateMinPreset, duplicateScope, performanceMode, preview?.nodeId, selectedProjectId]);

  const evaluateCurrentFileOrphan = useCallback(async () => {
    if (!preview || preview.nodeId <= 0) {
      setStatusText(preview
        ? "Check what links here works once Code Hangar has scanned this file. Try again in a moment."
        : "Open a file first, then press Check what links here.");
      return;
    }
    const searchSeq = fileOrphanSeq.current + 1;
    fileOrphanSeq.current = searchSeq;
    const expectedSelectionSeq = selectionSeq.current;
    const nodeId = preview.nodeId;
    const displayName = preview.displayName;
    setFileOrphanLoading(true);
    await yieldToUi();
    try {
      const status = await api.nodeOrphanStatus(preview.projectId, nodeId);
      if (searchSeq !== fileOrphanSeq.current || expectedSelectionSeq !== selectionSeq.current) return;
      setOrphanStatusByMembership((current) => ({
        ...current,
        [fileMembershipKey(preview.projectId, nodeId)]: status
      }));
      setStatusText(orphanReferenceStatusText(displayName, status));
    } catch (error) {
      if (searchSeq !== fileOrphanSeq.current || expectedSelectionSeq !== selectionSeq.current) return;
      setStatusText(backendErrorLine(error, "check what links here"));
    } finally {
      if (searchSeq === fileOrphanSeq.current && expectedSelectionSeq === selectionSeq.current) setFileOrphanLoading(false);
    }
  }, [preview]);

  // Declared before the first navigation callback that records history
  // (inspectCurrentFileDuplicates below) — everything else lives further down.
  const historyFileNodeId = projectView === "files" && !folderExplanation
    && preview && preview.projectId === selectedProjectId && preview.nodeId > 0 ? preview.nodeId : undefined;
  const currentWorkspaceRoute = useCallback((includeReader = false): WorkspaceHistoryRoute => {
    const route: WorkspaceHistoryRoute = {
      primaryView, projectView, discoverView, settingsView, rightPaneView,
      selectedProjectId: selectedProjectId != null && selectedProjectId > 0 ? selectedProjectId : null
    };
    if (includeReader && primaryView === "project") {
      if (previewSession) route.conversation = previewSession;
      else if (historyFileNodeId) route.fileNodeId = historyFileNodeId;
    }
    if (includeReader && primaryView === "discover" && discoverView === "projects" && discoveryConversationListRef.current) {
      route.conversationList = discoveryConversationListRef.current;
    }
    return route;
  }, [discoverView, historyFileNodeId, previewSession, primaryView, projectView, rightPaneView, selectedProjectId, settingsView]);

  const pushWorkspaceRoute = useCallback((
    next: Partial<WorkspaceRoute>,
    options?: { recordCurrent?: boolean }
  ) => {
    const current = currentWorkspaceRoute(true);
    const planned = { ...current, ...next };
    const leavesConversation = current.conversation !== undefined && next.primaryView === "project";
    if (!shouldRecordWorkspaceRoute(current, planned, options?.recordCurrent || leavesConversation)) return;
    // Composite flows (e.g. selectProject then showReview in one tick) push the same
    // origin route twice; collapsing consecutive duplicates keeps Back a single press.
    setViewBackStack((stack) => {
      const top = stack.at(-1);
      if (top && sameWorkspaceRoute(top, current) && top.fileNodeId === current.fileNodeId
        && top.conversationList === current.conversationList
        && top.conversation?.path === current.conversation?.path) return stack;
      return [...stack.slice(-39), current];
    });
    setViewForwardStack([]);
  }, [currentWorkspaceRoute]);

  useEffect(() => {
    if (!startupRouteResolved || tourReplayOriginRef.current) return;
    window.localStorage.setItem(LAST_WORKSPACE_ROUTE_STORAGE_KEY, JSON.stringify(currentWorkspaceRoute()));
  }, [currentWorkspaceRoute, startupRouteResolved]);

  const inspectCurrentFileDuplicates = useCallback(async () => {
    invalidateShellOpenIntent();
    if (!preview || preview.nodeId <= 0) {
      setStatusText(preview
        ? "Duplicates can be checked once Code Hangar has scanned this file."
        : "Open a file first to look for its duplicates.");
      return;
    }
    setDuplicateScope("file");
    setDuplicateMinPreset("0");
    setDuplicateFileKind("all");
    setDuplicateLimit(25);
    // Record the origin screen so Back returns to it.
    pushWorkspaceRoute({ primaryView: "discover", discoverView: "duplicates", rightPaneView: "duplicates" });
    setPrimaryView("discover");
    setDiscoverView("duplicates");
    setRightPaneView("duplicates");
    await loadDuplicateCandidates({
      scope: "file",
      minPreset: "0",
      fileKind: "all",
      limit: 25,
      currentFileNodeId: preview.nodeId
    });
  }, [invalidateShellOpenIntent, loadDuplicateCandidates, preview, pushWorkspaceRoute]);

  const buildPreviewPlan = useCallback(async (explicitNodeId?: number) => {
    const targetNodeId = explicitNodeId ?? planTargetNode?.nodeId ?? selectedProjectId;
    if (planLoading) {
      // The running check is for another project, folder or file: stop it. Review &
      // clean starts the check of this one as soon as that one has ended.
      if (targetNodeId && planInFlightTargetRef.current !== null && planInFlightTargetRef.current !== targetNodeId) {
        if (planJobId) void api.operationPlanCancel(planJobId).catch(() => undefined);
        setStatusText("Stopping the other cleanup check. This one starts next. Checking changes nothing.");
        return;
      }
      setStatusText("A cleanup check is already running. Stop it before starting another.");
      return;
    }
    if (!targetNodeId) {
      setStatusText("Pick a project in the sidebar first, then run the cleanup check.");
      return;
    }
    planInFlightTargetRef.current = targetNodeId;
    setPlanLoading(true);
    setPlanFailure(null);
    setReportError(null);
    setPlanJobStatus(null);
    setOperationPlan(null);
    setRiskReport(null);
    setLastMutationMove(null);
    try {
      const jobId = await api.operationPlanStart(targetNodeId, "Read-only local review", performanceMode);
      setPlanJobId(jobId);
      setStatusText("Cleanup check started. Checking changes nothing, and you can keep working.");
    } catch (error) {
      setStatusText(backendErrorLine(error, "run the cleanup check", { unchanged: "Nothing changed." }));
      setPlanFailure(backendErrorParagraph(error, "run the cleanup check", { unchanged: "Nothing changed." }));
      setPlanLoading(false);
    }
  }, [performanceMode, planJobId, planLoading, planTargetNode, selectedProjectId]);

  // The reason belongs to the project, folder or file that was checked: picking another clears it.
  useEffect(() => {
    setPlanFailure(null);
  }, [planTargetNode?.nodeId, selectedProjectId]);
  useEffect(() => {
    riskReportExportSeqRef.current += 1;
    setReportError(null);
    setReportLoading(false);
  }, [planTargetNode?.nodeId, selectedProjectId]);
  useEffect(() => {
    setFoldersActionErrorState(null);
  }, [primaryView, settingsView]);

  const cancelPreviewPlan = useCallback(async () => {
    if (!planJobId) return;
    try {
      await api.operationPlanCancel(planJobId);
      setStatusText("Stopping the cleanup check…");
      setPlanJobStatus((current) => current ? { ...current, state: "cancelling", message: "Stopping the check…" } : current);
    } catch (error) {
      setStatusText(backendErrorLine(error, "stop the cleanup check"));
    }
  }, [planJobId]);

  useEffect(() => {
    if (!planJobId) return;
    let stopped = false;
    let timer: number | undefined;

    const poll = async () => {
      try {
        const status = await api.operationPlanStatus(planJobId);
        if (stopped) return;
        setPlanJobStatus(status);
        if (status.state === "completed") {
          setOperationPlan(status.plan ?? null);
          setRiskReport(status.report ?? null);
          setReportError(null);
          setPlanLoading(false);
          setPlanJobId(null);
          setStatusText(status.plan
            ? `Cleanup check done for ${status.plan.target.displayName}. Nothing changed.`
            : "Cleanup check done. Nothing changed.");
          return;
        }
        if (status.state === "cancelled") {
          setPlanLoading(false);
          setPlanJobId(null);
          setStatusText("You stopped the cleanup check. Nothing changed.");
          return;
        }
        if (status.state === "failed") {
          setPlanLoading(false);
          setPlanJobId(null);
          setStatusText(backendErrorLine(status.error ?? status.message, "finish the cleanup check", { unchanged: "Nothing changed." }));
          setPlanFailure(backendErrorParagraph(status.error ?? status.message, "finish the cleanup check", { unchanged: "Nothing changed." }));
          return;
        }
        timer = window.setTimeout(poll, document.hidden ? 2_000 : 500);
      } catch (error) {
        if (stopped) return;
        setPlanLoading(false);
        setPlanJobId(null);
        setStatusText(backendErrorLine(error, "keep track of the cleanup check", { next: "Press Run cleanup check to try again." }));
        setPlanFailure(backendErrorParagraph(error, "keep track of the cleanup check", { next: "Press Run cleanup check to try again." }));
      }
    };

    void poll();
    return () => {
      stopped = true;
      if (timer !== undefined) window.clearTimeout(timer);
    };
  }, [planJobId]);

  const exportRiskReport = useCallback(async () => {
    const requestSeq = ++riskReportExportSeqRef.current;
    const isCurrent = () => riskReportExportSeqRef.current === requestSeq;
    setReportLoading(true);
    setReportError(null);
    try {
      const report = activeRiskReport ?? (activeOperationPlan ? await api.riskReportBuild(activeOperationPlan, performanceMode) : null);
      if (!isCurrent()) return;
      if (!report) {
        const message = "Run the cleanup check before saving a report.";
        setReportError(message);
        setStatusText(message);
        return;
      }
      const path = await api.pickReportPath();
      if (!isCurrent()) return;
      // Closing the file picker is the person's choice, so it reports nothing.
      if (!path) return;
      const result = await api.riskReportExport(report, path);
      if (isCurrent()) {
        setRiskReport(report);
      }
      setStatusText(`Report saved to ${result.path} (${formatBytes(result.bytesWritten)}).`);
    } catch (error) {
      const message = backendErrorLine(error, "save the report");
      if (isCurrent()) {
        setReportError(message);
      }
      setStatusText(message);
    } finally {
      if (isCurrent()) {
        setReportLoading(false);
      }
    }
  }, [activeOperationPlan, activeRiskReport, performanceMode]);

  const loadProjects = useCallback(async () => {
    const ticket = projectListOrderRef.current.issue();
    const loaded = await api.projectsList();
    if (!projectListOrderRef.current.accept(ticket)) return;
    setProjects(loaded);
    setProjectsFromCache(false);
    if (selectedProjectId === null) {
      const nextProjectId = visibleProjects(loaded, showDemoProjects)[0]?.id ?? null;
      beginProject(nextProjectId);
      setSelectedProjectId(nextProjectId);
    }
  }, [beginProject, selectedProjectId, showDemoProjects]);

  const loadProjectsLite = useCallback(async () => {
    const ticket = projectListOrderRef.current.issue();
    const loaded = await api.projectsListLite();
    if (!projectListOrderRef.current.accept(ticket)) return loaded;
    setProjects(loaded);
    setProjectsFromCache(false);
    if (selectedProjectId === null) {
      const nextProjectId = visibleProjects(loaded, showDemoProjects)[0]?.id ?? null;
      beginProject(nextProjectId);
      setSelectedProjectId(nextProjectId);
    }
    return loaded;
  }, [beginProject, selectedProjectId, showDemoProjects]);

  const refreshAfterScanFinish = useCallback(async () => {
    setBackgroundStatus("Refreshing scan state.");
    previewCacheRef.current.clear();
    setGraphMapRevision((current) => current + 1);
    // The open file's links were read before this scan: File links reads them again
    // (an answer already on its way is dropped). The file details keep the old ones
    // meanwhile; links read as last saved carry their own "may be out of date" mark.
    relationshipsGenerationRef.current += 1;
    setRelationshipsMembership(null);
    // A finished scan is what makes the footprint totals wrong, wherever the
    // user happens to be standing. Refreshing the dashboard only when the
    // Overview is on screen meant a project rescanned from its own Re-scan
    // button — the usual way — kept its previous size on the space page.
    setFootprintRevision((current) => current + 1);
    try {
      await loadProjects();
      await yieldToUi();
      await refreshSideData();
      await yieldToUi();
      window.setTimeout(() => {
        void (async () => {
          try {
            if (primaryView === "overview" || rightPaneView === "dashboard") {
              dashboardAutoLoadAttemptedRef.current = false;
              await loadDashboardData(true);
            }
            if (selectedProjectId) {
              await loadProjectData(selectedProjectId, false);
            }
          } catch (error) {
            setStatusText(backendErrorLine(error, "update the screen after the scan"));
          } finally {
            setBackgroundStatus(null);
          }
        })();
      }, 250);
    } catch (error) {
      setBackgroundStatus(null);
      setStatusText(backendErrorLine(error, "update the screen after the scan"));
    }
  }, [loadDashboardData, loadProjectData, loadProjects, primaryView, refreshSideData, rightPaneView, selectedProjectId]);

  const prepareDiscoverScope = useCallback((view: DiscoverView, projectId: number | null) => {
    if (view === "search") {
      setDocumentScope((current) => scopeForDocumentSearchEntry(current, projectId));
      return;
    }
    if (view === "lost" || view === "assets") {
      setOrphanScope((current) => scopeForDiscoveryEntry(current, projectId));
      return;
    }
    if (view === "duplicates") {
      setDuplicateScope((current) => scopeForDiscoveryEntry(current, projectId));
    }
  }, []);

  const applyWorkspaceRoute = useCallback((route: WorkspaceHistoryRoute, openFile?: (nodeId: number, options: OpenNodeOptions) => Promise<void>) => {
    invalidateShellOpenIntent();
    const safeRoute = route.selectedProjectId != null && route.selectedProjectId > 0
      ? route
      : { ...route, selectedProjectId: null };
    setPreviewSession(safeRoute.conversation ?? null);
    if (safeRoute.selectedProjectId !== selectedProjectId) {
      if (planJobId) void api.operationPlanCancel(planJobId);
      selectionSeq.current += 1;
      beginProject(safeRoute.selectedProjectId);
      manualPreviewClearProjectRef.current = null;
      setFolderExplanation(null);
      setRelationships(null);
      setRelationshipsMembership(null);
      setRelationshipsLoading(false);
      setFileOrphanLoading(false);
      setPlanTargetNode(null);
      setOperationPlan(null);
      setRiskReport(null);
      setPlanJobId(null);
      setPlanJobStatus(null);
      setPlanLoading(false);
      setPreview(null);
      setTabs([]);
      setBackStack([]);
      setForwardStack([]);
      setSelectedProjectId(safeRoute.selectedProjectId);
    }
    setPrimaryView(safeRoute.primaryView);
    setProjectSidebarFocus(safeRoute.primaryView === "project" || safeRoute.primaryView === "review");
    setProjectView(safeRoute.projectView);
    setDiscoverView(safeRoute.discoverView);
    if (safeRoute.primaryView === "discover") {
      if (safeRoute.discoverView === "projects") discoveryConversationListRef.current = safeRoute.conversationList ?? null;
      prepareDiscoverScope(safeRoute.discoverView, safeRoute.selectedProjectId);
    }
    if (safeRoute.discoverView === "lost" || safeRoute.discoverView === "assets") {
      setOrphanMode(safeRoute.discoverView);
    }
    setSettingsView(safeRoute.settingsView);
    setRightPaneView(safeRoute.rightPaneView);
    setStatusText(workspaceRouteStatusText(safeRoute));
    if (openFile && safeRoute.fileNodeId && safeRoute.selectedProjectId
      && (safeRoute.selectedProjectId !== selectedProjectId || safeRoute.fileNodeId !== historyFileNodeId)) {
      return openFile(safeRoute.fileNodeId, {
        projectId: safeRoute.selectedProjectId, refreshOnly: true, replaceHistory: true, recordRecent: false,
        historyRequest: historyNavigationSeq.current
      });
    }
  }, [beginProject, historyFileNodeId, invalidateShellOpenIntent, planJobId, prepareDiscoverScope, selectedProjectId]);

  const selectProject = useCallback((
    projectId: number,
    options?: { preserveShellIntent?: boolean }
  ) => {
    if (!options?.preserveShellIntent) invalidateShellOpenIntent();
    setPreviewSession(null);
    setProjectSidebarFocus(true);
    pushWorkspaceRoute({
      primaryView: "project",
      projectView: "context",
      rightPaneView: "inspector",
      selectedProjectId: projectId > 0 ? projectId : null
    });
    if (projectId === selectedProjectId) {
      setPrimaryView("project");
      setProjectView("context");
      setRightPaneView("inspector");
      const activation = selectedProjectActivation(projectWorkspace.loadStatus);
      if (activation === "reuse") {
        setStatusText("Back to this project's docs.");
      } else if (activation === "wait") {
        setStatusText("Back to this project's docs. It's still loading.");
      } else {
        setStatusText("Back to this project's docs. Trying to load it again.");
        void loadProjectData(projectId);
      }
      return;
    }
    if (planJobId) void api.operationPlanCancel(planJobId);
    selectionSeq.current += 1;
    beginProject(projectId);
    manualPreviewClearProjectRef.current = null;
    setFolderExplanation(null);
    setRelationships(null);
    setRelationshipsMembership(null);
    setRelationshipsLoading(false);
    setFileOrphanLoading(false);
    setPlanTargetNode(null);
    setOperationPlan(null);
    setRiskReport(null);
    setPlanJobId(null);
    setPlanJobStatus(null);
    setPlanLoading(false);
    setPreview(null);
    setTabs([]);
    setBackStack([]);
    setForwardStack([]);
    setSelectedProjectId(projectId);
    setPrimaryView("project");
    setProjectView("context");
    setRightPaneView("inspector");
    setStatusText("Opening the project…");
  }, [beginProject, invalidateShellOpenIntent, loadProjectData, planJobId, projectWorkspace.loadStatus, pushWorkspaceRoute, selectedProjectId]);

  const handleProjectSearchKeyDown = useCallback((event: ReactKeyboardEvent<HTMLInputElement>) => {
    const action = projectSearchKeyAction(event.key, projectQuery, orderedDisplayedProjects.all.length);
    if (action === "none") return;
    event.preventDefault();
    if (action === "clear") {
      setProjectQuery("");
      setStatusText("Project filter cleared.");
      return;
    }
    const target = orderedDisplayedProjects.all[0];
    if (!target) return;
    selectProject(target.id);
    setStatusText(`Opened ${target.name}.`);
  }, [orderedDisplayedProjects.all, projectQuery, selectProject]);

  const showOverview = useCallback((options?: { preserveShellIntent?: boolean }) => {
    if (!options?.preserveShellIntent) invalidateShellOpenIntent();
    dashboardAutoLoadAttemptedRef.current = false;
    pushWorkspaceRoute({ primaryView: "overview", rightPaneView: "dashboard" });
    setPrimaryView("overview");
    setRightPaneView("dashboard");
    setStatusText(workspaceRouteStatusText({ primaryView: "overview" }));
  }, [invalidateShellOpenIntent, pushWorkspaceRoute]);

  const showProjectWorkspace = useCallback((view: ProjectView = "context") => {
    invalidateShellOpenIntent();
    setProjectSidebarFocus(true);
    pushWorkspaceRoute({ primaryView: "project", projectView: view, rightPaneView: "inspector" });
    setPreviewSession(null);
    setPrimaryView("project");
    setProjectView(view);
    setRightPaneView("inspector");
    setStatusText(statusWithSidebarNote(
      workspaceRouteStatusText({ primaryView: "project", projectView: view }),
      view === "files" && filesTabHidesSidebarRef.current
    ));
  }, [invalidateShellOpenIntent, pushWorkspaceRoute]);

  const openProjectRecap = useCallback((projectId: number) => {
    selectProject(projectId);
    setProjectSidebarFocus(true);
    pushWorkspaceRoute({
      primaryView: "project",
      projectView: "recap",
      rightPaneView: "inspector",
      selectedProjectId: projectId
    });
    setPrimaryView("project");
    setProjectView("recap");
    setRightPaneView("inspector");
    setStatusText(workspaceRouteStatusText({ primaryView: "project", projectView: "recap" }));
  }, [pushWorkspaceRoute, selectProject]);

  const showDiscover = useCallback((view: DiscoverView) => {
    invalidateShellOpenIntent();
    const rightPaneView: RightPaneView = view === "search" || view === "projects" ? "search" : view === "duplicates" ? "duplicates" : view === "organize" ? "organize" : "orphans";
    prepareDiscoverScope(view, selectedProjectId);
    pushWorkspaceRoute({
      primaryView: "discover",
      discoverView: view,
      rightPaneView
    });
    setPrimaryView("discover");
    setDiscoverView(view);
    setStatusText(workspaceRouteStatusText({ primaryView: "discover", discoverView: view }));
    if (view === "search" || view === "projects") {
      setRightPaneView("search");
      return;
    }
    if (view === "duplicates") {
      setRightPaneView("duplicates");
      return;
    }
    if (view === "organize") {
      setRightPaneView("organize");
      return;
    }
    setOrphanMode(view);
    setRightPaneView("orphans");
  }, [invalidateShellOpenIntent, prepareDiscoverScope, pushWorkspaceRoute, selectedProjectId]);

  const focusProjectPicker = useCallback(() => {
    if (displayedProjects.length === 0) {
      showDiscover("projects");
      setStatusText("Find your projects first, then pick one.");
      return;
    }
    setProjectSidebarFocus(false);
    setPaneCollapsed((current) => ({ ...current, left: false }));
    setSidebarCollapsed((current) => ({ ...current, projects: false }));
    setProjectQuery("");
    setStatusText("Pick a project in the sidebar, or type to filter the list.");
    const focusSearch = () => {
      const input = projectSearchInputRef.current;
      if (!input) return;
      input.scrollIntoView({ block: "center", inline: "nearest" });
      input.focus();
      input.select();
    };
    if (typeof window === "undefined" || typeof window.requestAnimationFrame !== "function") {
      focusSearch();
      return;
    }
    window.requestAnimationFrame(() => window.requestAnimationFrame(focusSearch));
  }, [displayedProjects.length, showDiscover]);

  const showReview = useCallback(() => {
    invalidateShellOpenIntent();
    setProjectSidebarFocus(true);
    pushWorkspaceRoute({ primaryView: "review", rightPaneView: "inspector" });
    setPrimaryView("review");
    setRightPaneView("inspector");
    setStatusText(workspaceRouteStatusText({ primaryView: "review" }));
  }, [invalidateShellOpenIntent, pushWorkspaceRoute]);

  // Every way into Review & clean starts the cleanup check, which changes
  // nothing. It runs once per arrival and per target: after Stop, or once a
  // check for this target exists, it waits for the person to press Check again.
  const reviewAutoCheckKeyRef = useRef<string | null>(null);
  useEffect(() => {
    if (primaryView !== "review") {
      reviewAutoCheckKeyRef.current = null;
      return;
    }
    const targetNodeId = planTargetNode?.nodeId ?? selectedProjectId;
    const key = `${targetNodeId}:${reviewCheckRequest}`;
    if (targetNodeId == null || reviewAutoCheckKeyRef.current === key) return;
    if (planLoading || planJobId) {
      // A check of this target is running: this arrival is served. A check of
      // another item is still ending: leave this arrival open so it starts next.
      if (planInFlightTargetRef.current === targetNodeId) reviewAutoCheckKeyRef.current = key;
      return;
    }
    // A backup or move holds the files: check once it has finished.
    if (mutationBusy) return;
    reviewAutoCheckKeyRef.current = key;
    if (activeOperationPlan) return;
    void buildPreviewPlan(targetNodeId);
  }, [activeOperationPlan, buildPreviewPlan, mutationBusy, planJobId, planLoading, planTargetNode, primaryView, reviewCheckRequest, selectedProjectId]);

  // --- First-run guided tour ---------------------------------------------------
  // Use the current project when possible, then the first real project, and only
  // fall back to a built-in example when the inventory is empty.
  const selectTourExample = useCallback((options?: { preserveCurrentWorkspace?: boolean }) => {
    const current = selectedProjectId == null
      ? undefined
      : projects.find((project) => project.id === selectedProjectId);
    if (current && options?.preserveCurrentWorkspace) {
      // A guide's destination owns the route change. Re-selecting this project
      // would record an intermediate Context route even when already at the
      // destination, adding a no-op Back entry and clearing Forward history.
      setPreviewSession(null);
      if (selectedProjectActivation(projectWorkspace.loadStatus) === "reload") {
        void loadProjectData(current.id);
      }
      return;
    }
    // Prefer a project whose folder is still there: opening one whose folder was moved
    // or deleted shows the tour an error instead of the project.
    const folderFound = (project: ProjectSummary) => projectWatchStatus(project)?.state !== "missing";
    const example = current
      ?? projects.find((project) => !isDemoProject(project) && folderFound(project))
      ?? projects.find((project) => !isDemoProject(project))
      ?? projects[0];
    if (example) {
      selectProject(example.id);
    }
  }, [loadProjectData, projectWatchStatus, projectWorkspace.loadStatus, projects, selectProject, selectedProjectId]);

  const startTour = useCallback(() => {
    const route = currentWorkspaceRoute();
    // Capture before a lazy tour or a step can replace the originating screen.
    tourReplayFocusRef.current = {
      original: document.activeElement instanceof HTMLElement ? document.activeElement : null,
      view: route.settingsView
    };
    // With no projects of your own, the replay lists and opens example projects,
    // so it shows hidden ones until it closes.
    const examples = replayExampleVisibility(realProjectCount, demosVisible, showDemoProjects);
    tourReplayOriginRef.current = {
      route,
      backStack: [...viewBackStack],
      forwardStack: [...viewForwardStack],
      paneCollapsed: { ...paneCollapsed },
      demoPreference: examples.restore
    };
    if (examples.restore !== undefined) setShowDemoProjects(examples.during);
    setAddProjectsVisible(false);
    setPaneCollapsed((current) => ({ ...current, left: false }));
    setTourMode("replay");
  }, [currentWorkspaceRoute, demosVisible, paneCollapsed, realProjectCount, showDemoProjects, viewBackStack, viewForwardStack]);

  const returnReplayFocus = useCallback(() => {
    const origin = tourReplayFocusRef.current;
    if (!origin) return null;
    return replayFocusTarget(origin.original, origin.view === "learning" ? learningTourTriggerRef.current : appearanceTourTriggerRef.current);
  }, []);

  const closeReplayTour = useCallback((status: string) => {
    const origin = tourReplayOriginRef.current;
    tourReplayOriginRef.current = null;
    setTourMode(null);
    if (origin) {
      applyWorkspaceRoute(origin.route);
      setViewBackStack(origin.backStack);
      setViewForwardStack(origin.forwardStack);
      setPaneCollapsed(origin.paneCollapsed);
      // Examples the replay showed are hidden again, as they were saved.
      if (origin.demoPreference !== undefined) setShowDemoProjects(origin.demoPreference);
    }
    setStatusText(status);
  }, [applyWorkspaceRoute]);

  const finishTour = useCallback((choice: TourFinishChoice = "primary") => {
    window.localStorage.setItem(tutorialStorageKey, "1");
    if (tourMode === "replay") {
      closeReplayTour("Tour finished. Everything is as you left it.");
      return;
    }
    setTourMode(null);
    showOverview();
    if (!tourHasRealProjects) {
      // Ending the tour never hides the example projects or saves a choice about
      // them: they go away only when the person hides
      // them, or on their own once a project of their own is added.
      if (choice === "primary") setAddProjectsVisible(true);
      setStatusText("Tour finished. Example projects stay until you add yours. Replay the tour from Settings › Help & tutorials.");
    } else {
      setStatusText("Tour finished. Pick a project and start with What changed.");
    }
  }, [closeReplayTour, showOverview, tourHasRealProjects, tourMode]);

  const skipTour = useCallback(() => {
    window.localStorage.setItem(tutorialStorageKey, "1");
    if (tourMode === "replay") {
      closeReplayTour("Tour closed. Everything is as you left it. Replay it any time from Settings › Help & tutorials.");
      return;
    }
    // Skipping only closes the tour: the example projects stay as
    // they were and Add projects stays closed. The last step's Add projects…
    // (finishTour) opens Add projects; nothing hides the examples.
    setTourMode(null);
    showOverview();
    setStatusText(tourHasRealProjects
      ? "Tour closed. Replay it any time from Settings › Help & tutorials."
      : "Tour closed. Example projects stay until you add yours. Replay the tour from Settings › Help & tutorials.");
  }, [closeReplayTour, showOverview, tourHasRealProjects, tourMode]);

  // Connector copy lives in a Connector-only chunk. These base steps therefore
  // remain the only tutorial text physically present in the Local bundle.
  const tourSteps: TourStep[] = guidedTourStepCopy(tourMode ?? "first-run", tourHasRealProjects, fileActions).map((copy) =>
    copy.selector === TOUR_SELECTORS.workspace || copy.selector === TOUR_SELECTORS.safeManage
      ? { ...copy, before: selectTourExample }
      : copy.selector === TOUR_SELECTORS.learning
        ? { ...copy, before: () => showSettings("learning") }
      : { ...copy }
  );

  const showRecovery = useCallback(() => {
    invalidateShellOpenIntent();
    pushWorkspaceRoute({ primaryView: "recovery", rightPaneView: "activity" });
    setPrimaryView("recovery");
    setRightPaneView("activity");
    setStatusText(workspaceRouteStatusText({ primaryView: "recovery" }));
    void refreshRecoveryData();
  }, [invalidateShellOpenIntent, pushWorkspaceRoute, refreshRecoveryData]);

  const showSettings = useCallback((view: SettingsView) => {
    invalidateShellOpenIntent();
    const nextRightPane = view === "protection" ? "zones" : "inspector";
    pushWorkspaceRoute({
      primaryView: "settings",
      settingsView: view,
      rightPaneView: nextRightPane
    });
    setPrimaryView("settings");
    setSettingsView(view);
    setRightPaneView(nextRightPane);
    setStatusText(workspaceRouteStatusText({ primaryView: "settings", settingsView: view }));
  }, [invalidateShellOpenIntent, pushWorkspaceRoute]);

  // A connected app's permanent-delete request opens Recovery with that file highlighted.
  const openRecoveryFor = useCallback((focusPath?: string) => {
    setRecoveryFocusPath(focusPath ?? null);
    showRecovery();
  }, [showRecovery]);

  // Files Code Hangar has seen deleted permanently. A connected app's request for one
  // of them can then be closed as handled, through the same path as Reject.
  const handledFinalRemoveEntryIds = useMemo(
    () => computeHandledFinalRemoveEntryIds(mutationActivity?.storedEntries ?? [], finalRemoveResult),
    [finalRemoveResult, mutationActivity?.storedEntries]
  );

  useEffect(() => {
    if (primaryView !== "recovery") setRecoveryFocusPath(null);
  }, [primaryView]);

  const openLearningDestination = useCallback((destination: LearningDestination) => {
    if (destination.kind !== "settings" || !destination.section) setLearningFocus(null);
    switch (destination.kind) {
      case "overview":
        showOverview();
        break;
      case "add-projects":
        setAddProjectsVisible(true);
        break;
      case "project":
        selectTourExample({ preserveCurrentWorkspace: true });
        showProjectWorkspace(destination.view);
        break;
      case "discover":
        showDiscover(destination.view);
        break;
      case "review":
        selectTourExample({ preserveCurrentWorkspace: true });
        showReview();
        break;
      case "recovery":
        showRecovery();
        break;
      case "settings":
        showSettings(destination.view);
        if (destination.section) setLearningFocus((current) => ({ section: destination.section!, request: (current?.request ?? 0) + 1 }));
        break;
    }
  }, [selectTourExample, showDiscover, showOverview, showProjectWorkspace, showRecovery, showReview, showSettings]);

  const learningSectionRefs = useMemo(() => {
    const request = primaryView === "settings" && settingsView === "connector" ? learningFocus : null;
    return createLearningSectionRefs(request?.section ?? null, () => {
      // Consume only the request whose real section mounted and received focus.
      // A later tutorial destination must not be cleared by an older frame.
      setLearningFocus((current) => current === request ? null : current);
    });
  }, [learningFocus, primaryView, settingsView]);

  // --- AI Connector: setup links, the Guide button and waiting requests (connector edition only) ---
  const openLearningDestinationRef = useRef(openLearningDestination);
  useEffect(() => { openLearningDestinationRef.current = openLearningDestination; }, [openLearningDestination]);

  // Opens where requests from AI apps are answered: Connected AI apps (a key an app asks
  // you to type waits there too). Settings in the navigation and the "asking for your
  // approval" notice both open them this way.
  const openAiRequests = useCallback(() => {
    openLearningDestination({ kind: "settings", view: "connector", section: "connected-apps" });
  }, [openLearningDestination]);
  const openAiRequestsRef = useRef(openAiRequests);
  useEffect(() => { openAiRequestsRef.current = openAiRequests; }, [openAiRequests]);

  // "Set up Explain with AI" / "Set up Second opinion" buttons live deep inside lazily-loaded AI panels.
  // They ask for their settings page with a window event (aiTasks.requestAiSetup), so no
  // callback has to be threaded through every view in between.
  useEffect(() => {
    if (!connectorFrontendBuild) return;
    const openAiSetup = (event: Event) => {
      const section = (event as CustomEvent<AiSetupSection>).detail;
      openLearningDestinationRef.current(section === "provider"
        ? { kind: "settings", view: "connector", section: "provider" }
        : { kind: "settings", view: "connector" });
    };
    window.addEventListener(AI_SETUP_REQUEST_EVENT, openAiSetup);
    return () => window.removeEventListener(AI_SETUP_REQUEST_EVENT, openAiSetup);
  }, []);

  // The Guide button on Settings › AI assistance opens the guide for the section in use.
  const [aiSettingsSection, setAiSettingsSection] = useState<LearningSection>("provider");
  const aiSettingsGuide: LearningTutorialId | null = connectorFrontendBuild && primaryView === "settings" && settingsView === "connector"
    ? aiSettingsSection === "second-opinion" ? "ai-cleanup" : aiSettingsSection === "manual-tools" ? "manual-ai-tools" : aiSettingsSection === "connected-apps" ? "connected-ai-apps" : "ai-explain"
    : null;

  const announceConnectedApp = useCallback((appLabel: string) => {
    showMoment({ tone: "success", title: `${appLabel} is connected`, detail: `Restart ${appLabel}, then look for Code Hangar in its tools.` });
  }, [showMoment]);

  // Requests from connected AI apps wait in Settings › AI assistance. Say so wherever the
  // person is, but only while "Let AI apps make changes" is on (the only way an app
  // can file one), using the existing local request list every 20 seconds.
  const [aiRequestsEnabled, setAiRequestsEnabled] = useState(false);
  // The Connected AI apps list also reports this count. Connected apps can no longer
  // send a key (request_key_save is retired): they ask, and you type it.
  const [aiRequestsWaiting, setAiRequestsWaiting] = useState(0);
  const aiRequestIdsSeen = useRef<Set<number>>(new Set());
  const aiSettingsOnScreenRef = useRef(false);
  useEffect(() => {
    aiSettingsOnScreenRef.current = primaryView === "settings" && settingsView === "connector";
  }, [primaryView, settingsView]);
  useEffect(() => {
    if (!connectorFrontendBuild) return;
    let cancelled = false;
    void requireConnectorApi()
      .then((connectorApi) => connectorApi.mcpFullControlEnabled())
      .then((enabled) => { if (!cancelled) setAiRequestsEnabled(enabled); })
      .catch(() => { /* Unknown: stay quiet. Settings still lists waiting requests. */ });
    return () => { cancelled = true; };
  }, []);
  useEffect(() => {
    if (!connectorFrontendBuild || !aiRequestsEnabled) {
      aiRequestIdsSeen.current = new Set();
      return;
    }
    let cancelled = false;
    let timer: number | null = null;
    // One check at a time: a request answered during a check asks for one more after it.
    let checking = false;
    let checkAgain = false;
    // True only while this check tells the page about new requests, so it doesn't answer itself.
    let announcing = false;
    const poll = async () => {
      if (checking) {
        checkAgain = true;
        return;
      }
      checking = true;
      if (timer !== null) window.clearTimeout(timer);
      timer = null;
      try {
        const connectorApi = await requireConnectorApi();
        const pending = await connectorApi.agentRequestsPending();
        if (cancelled) return;
        const fresh = pending.filter((request) => !aiRequestIdsSeen.current.has(request.id));
        aiRequestIdsSeen.current = new Set(pending.map((request) => request.id));
        setAiRequestsWaiting(pending.length);
        if (fresh.length > 0) {
          announcing = true;
          try {
            window.dispatchEvent(new Event(AI_REQUESTS_CHANGED_EVENT));
          } finally {
            announcing = false;
          }
        }
        if (fresh.length > 0 && !aiSettingsOnScreenRef.current) {
          showMoment({
            tone: "attention",
            title: fresh.length === 1 ? `${fresh[0].agentName} is asking for your approval` : `${fresh.length} requests from AI apps are waiting`,
            detail: "Nothing happens until you approve.",
            action: { label: "Review", run: () => openAiRequestsRef.current() }
          });
        }
      } catch {
        // Best effort: Settings › AI assistance still lists waiting requests.
      } finally {
        checking = false;
        if (!cancelled) {
          if (checkAgain) {
            checkAgain = false;
            void poll();
          } else {
            timer = window.setTimeout(() => void poll(), 20_000);
          }
        }
      }
    };
    // A request answered in Settings › AI assistance changes the count on Settings now,
    // not at the next check.
    const checkNow = () => {
      if (!announcing) void poll();
    };
    window.addEventListener(AI_REQUESTS_CHANGED_EVENT, checkNow);
    void poll();
    return () => {
      cancelled = true;
      if (timer !== null) window.clearTimeout(timer);
      window.removeEventListener(AI_REQUESTS_CHANGED_EVENT, checkNow);
    };
  }, [aiRequestsEnabled, showMoment]);
  // Settings in the navigation shows how many requests wait there: AI Connector
  // only, and only while "Let AI apps make changes" is on.
  const aiRequestsBadge = useMemo<NavCountBadge | null>(() => {
    const waiting = aiRequestsWaiting;
    if (!connectorFrontendBuild || !aiRequestsEnabled || waiting <= 0) return null;
    const requests = waiting === 1 ? "1 request" : `${waiting.toLocaleString()} requests`;
    return {
      count: waiting,
      label: `${requests} from AI apps waiting`,
      help: `${requests} from AI apps ${waiting === 1 ? "is" : "are"} waiting for you in AI assistance. Nothing happens until you approve.`
    };
  }, [aiRequestsEnabled, aiRequestsWaiting]);
  // While that count shows, Settings in the navigation opens where the requests
  // are answered: Connected AI apps (openAiRequests). Otherwise, and always in
  // Local, it opens the Settings page used last, as before.
  const openSettingsFromNavigation = useCallback(() => {
    if (connectorFrontendBuild && aiRequestsBadge) {
      openAiRequests();
      return;
    }
    showSettings(settingsView);
  }, [aiRequestsBadge, openAiRequests, settingsView, showSettings]);

  // Closing or skipping a guide says where to find it again.
  const closeLearningTutorial = useCallback(() => {
    setLearningTutorialId(null);
    setStatusText("Guide closed. Open it again any time from Settings › Help & tutorials.");
  }, []);

  const completeLearningTutorial = useCallback((totalGuides: number) => {
    if (!learningTutorialId) return;
    const current = completedLearningTutorials;
    const next = current.includes(learningTutorialId) ? current : [...current, learningTutorialId];
    setCompletedLearningTutorials(next);
    try { window.localStorage.setItem(learningProgressStorageKey, JSON.stringify(next)); } catch { /* Reading a guide must work even when preferences cannot be stored. */ }
    setLearningTutorialId(null);
    setStatusText("Guide marked as read. More guides are in Settings › Help & tutorials.");
    showMoment({
      title: "Guide finished",
      count: next.length,
      countLabel: `of ${totalGuides} guides read`,
      action: { label: "Open Help & tutorials", run: () => showSettings("learning") }
    });
  }, [completedLearningTutorials, learningTutorialId, showMoment, showSettings]);

  const startPaneResize = useCallback(
    (pane: "left" | "right") => (event: MouseEvent<HTMLDivElement>) => {
      event.preventDefault();
      const startX = event.clientX;
      const startLeft = paneWidths.left;
      const startRight = paneWidths.right;
      document.body.classList.add("is-resizing-pane");

      const onMove = (moveEvent: globalThis.MouseEvent) => {
        const delta = moveEvent.clientX - startX;
        setPaneWidths({
          left: pane === "left" ? clamp(startLeft + delta, 176, 460) : startLeft,
          right: pane === "right" ? clamp(startRight - delta, 190, 560) : startRight
        });
      };

      const onUp = () => {
        document.body.classList.remove("is-resizing-pane");
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };

      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [paneWidths.left, paneWidths.right]
  );

  const startTreeResize = useCallback(
    (event: MouseEvent<HTMLDivElement>) => {
      event.preventDefault();
      const startX = event.clientX;
      const startWidth = treePaneWidth;
      document.body.classList.add("is-resizing-pane");

      const onMove = (moveEvent: globalThis.MouseEvent) => {
        setTreePaneWidth(clamp(startWidth + moveEvent.clientX - startX, 300, 720));
      };

      const onUp = () => {
        document.body.classList.remove("is-resizing-pane");
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };

      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [treePaneWidth]
  );

  const loadTreeChildren = useCallback(
    async (parentNavId: number | null, options?: { append?: boolean; offset?: number }) => {
      if (!selectedProjectId) return;
      const error = await loadProjectTreeChildren(selectedProjectId, parentNavId, options);
      if (error) {
        setStatusText(backendErrorLine(error, parentNavId === null ? "load the top of the file tree" : "load this folder"));
      }
    },
    [loadProjectTreeChildren, selectedProjectId]
  );

  const explainFolder = useCallback(async (item: NavItem) => {
    if (item.itemKind !== "directory") return;
    const folderSelectionSeq = selectionSeq.current + 1;
    selectionSeq.current = folderSelectionSeq;
    setRelationships(null);
    setRelationshipsMembership(null);
    setRelationshipsLoading(false);
    setFileOrphanLoading(false);
    try {
      const explanation = await api.folderExplanation(item.id);
      if (folderSelectionSeq !== selectionSeq.current) return;
      setFolderExplanation(explanation ? { ...explanation, nodeId: item.nodeId ?? null } : explanation);
      setPreview(null);
      setPrimaryView("project");
      setProjectView("files");
      setRightPaneView("inspector");
      setStatusText(explanation ? `Explaining folder ${explanation.displayName}` : `No folder explanation for ${item.displayName}`);
    } catch (error) {
      if (folderSelectionSeq !== selectionSeq.current) return;
      setStatusText(backendErrorLine(error, "explain this folder"));
    }
  }, []);

  const loadRelationshipsInBackground = useCallback((projectId: number, nodeId: number, expectedSeq: number, label: string) => {
    setRelationshipsLoading(true);
    const generation = relationshipsGenerationRef.current;
    void api.nodeRelationships(projectId, nodeId)
      .then((nextRelationships) => {
        if (expectedSeq !== selectionSeq.current) return;
        // A scan finished while this was on its way: its links are from before it.
        if (generation !== relationshipsGenerationRef.current) return;
        setRelationships(nextRelationships);
        setRelationshipsMembership(fileMembershipKey(projectId, nodeId));
      })
      .catch((error) => {
        if (expectedSeq !== selectionSeq.current) return;
        if (generation !== relationshipsGenerationRef.current) return;
        setRelationships(null);
        setRelationshipsMembership(null);
        setStatusText(backendErrorLine(error, `load the links for ${label}`));
      })
      .finally(() => {
        if (expectedSeq === selectionSeq.current) setRelationshipsLoading(false);
      });
  }, []);

  /**
   * The one place that applies Settings › When you open a document, called by every
   * path that opens a document: openNode (Project docs, the file tree, search results,
   * links inside a document, Quick open, Ctrl+K, recent and pinned items, tabs),
   * openShellFileImmediately (open from File Explorer) and the shell branch of
   * openWorkspaceTab. Each shows the document in Files, where the project sidebar
   * hides unless the person chose "Leave it as it is" (projectSidebarCollapsedForLayout);
   * with "Close it", the Details panel closes for this document (detailsClosedForDocument)
   * until the person shows it again. Restoring the last workspace and Back/Forward between
   * screens show a document already opened: the sidebar rule applies there, and Details
   * stays as the person left it. Clicking the Files tab opens no document and closes nothing.
   */
  const applyDocumentOpenLayout = useCallback(() => {
    if (documentOpenLayout(startupPreferencesRef.current).closeDetails) {
      setDetailsClosedForDocument(true);
    }
  }, []);

  const openNode = useCallback(
    async (nodeId: number, options?: OpenNodeOptions) => {
      const openSelectionSeq = selectionSeq.current + 1;
      selectionSeq.current = openSelectionSeq;
      const refreshOnly = options?.refreshOnly ?? false;
      // A file selected before Back or a different workspace destination must
      // not navigate the person away when its preview eventually arrives.
      const navigationAtOpen = options?.historyRequest ?? (refreshOnly ? null : historyNavigationSeq.current);
      const selectionIsCurrent = () => openSelectionSeq === selectionSeq.current
        && (navigationAtOpen == null || navigationAtOpen === historyNavigationSeq.current);
      if (!refreshOnly) setPreviewSession(null);
      const requestedMode = options?.mode ?? previewMode;
      const recordRecent = options?.recordRecent ?? true;
      const cacheKey = `${options?.projectId ?? "any"}:${nodeId}:${requestedMode}`;
      const cached = previewCacheRef.current.get(cacheKey);
      setRelationships(null);
      setRelationshipsMembership(null);
      setRelationshipsLoading(false);
      setFileOrphanLoading(false);
      setStatusText(cached ? `Opening ${cached.displayName}…` : "Opening file preview.");
      await yieldToUi();
      if (!selectionIsCurrent()) return false;
      let nextPreview: FilePreview;
      if (cached) {
        // Serve the cached preview instantly so switching between recently
        // opened files feels snappy; a background revalidation follows below.
        nextPreview = cached;
      } else {
        try {
          nextPreview = await api.filePreview(nodeId, requestedMode === "edit" ? "source" : requestedMode, recordRecent, previewPolicy, options?.projectId);
        } catch (error) {
          if (selectionIsCurrent()) {
            setRelationshipsLoading(false);
            setStatusText(backendErrorLine(error, "open this file"));
          }
          return false;
        }
        if (!selectionIsCurrent()) return false;
        if (options?.projectId != null && nextPreview.projectId !== options.projectId) {
          setRelationshipsLoading(false);
          setStatusText("Open failed: the document no longer belongs to the project returned by search.");
          return false;
        }
        previewCacheRef.current.set(cacheKey, nextPreview);
      }
      manualPreviewClearProjectRef.current = null;
      setFolderExplanation(null);
      const allowProjectSwitch = options?.allowProjectSwitch ?? true;
      const sidebarHiddenByOpen = !refreshOnly && documentOpenHidesSidebarRef.current;
      if (!refreshOnly) {
        // Record the origin screen (Overview, Discover, Settings…) so Back returns to it.
        pushWorkspaceRoute({
          primaryView: "project",
          projectView: "files",
          rightPaneView: "inspector",
          selectedProjectId: allowProjectSwitch && nextPreview.projectId ? nextPreview.projectId : selectedProjectId
        });
        setPrimaryView("project");
        setProjectView("files");
        setRightPaneView("inspector");
        applyDocumentOpenLayout();
      }
      if (requestedMode !== previewMode) {
        setPreviewMode(requestedMode);
      }
      if (!refreshOnly && allowProjectSwitch && nextPreview.projectId && nextPreview.projectId !== selectedProjectId) {
        manualPreviewClearProjectRef.current = null;
        beginProject(nextPreview.projectId);
        setSelectedProjectId(nextPreview.projectId);
      }
      setPreview((current) => {
        if (!options?.replaceHistory && shouldRecordFileHistoryEntry(current, nextPreview)) {
          setBackStack((stack) => appendFileHistoryEntry(stack, current, nextPreview));
          setForwardStack([]);
        }
        return nextPreview;
      });
      setTabs((current) => {
        const nextTab = {
          nodeId,
          projectId: nextPreview.projectId,
          label: nextPreview.displayName,
          path: nextPreview.displayPath || nextPreview.path
        };
        const existingIndex = current.findIndex((tab) => tab.nodeId === nodeId);
        if (existingIndex < 0) return [...current, nextTab].slice(-8);
        const existing = current[existingIndex];
        if (
          existing.projectId === nextTab.projectId
          && existing.label === nextTab.label
          && existing.path === nextTab.path
        ) return current;
        // The tab strip identifies tabs by node id. If another project reuses
        // that id, move this tab to the validated owner instead of rendering
        // two visually indistinguishable/ambiguous tabs.
        return current.map((tab, index) => index === existingIndex ? nextTab : tab);
      });
      if (!refreshOnly) sidebarHiddenByOpenNodeRef.current = sidebarHiddenByOpen ? nodeId : null;
      setStatusText(statusWithSidebarNote(
        nextPreview.state === "blocked" ? "Preview blocked by policy" : `Opened ${nextPreview.displayName}`,
        sidebarHiddenByOpen
      ));
      if ((options?.recordRecent ?? true) && nextPreview.state === "ready") {
        const openedAt = new Date().toISOString();
        setRecentItems((current) => [
          {
            nodeId,
            projectId: nextPreview.projectId,
            itemKind: "file",
            path: nextPreview.displayPath || nextPreview.path,
            openedAt
          },
          ...current.filter((item) => item.nodeId !== nodeId || item.projectId !== nextPreview.projectId)
        ].slice(0, 20));
        window.setTimeout(() => {
          void api.recentItemsList().then(setRecentItems).catch((error) => {
            setStatusText(backendErrorLine(error, "update the list of recent files"));
          });
        }, 350);
      }
      if (cached) {
        // Revalidate the cached preview against disk and record recent on the
        // backend; update the view only if this is still the active selection.
        void api
          .filePreview(nodeId, requestedMode, recordRecent, previewPolicy, options?.projectId)
          .then((fresh) => {
            if (options?.projectId != null && fresh.projectId !== options.projectId) return;
            if (selectionIsCurrent()) {
              previewCacheRef.current.set(cacheKey, fresh);
              setPreview((current) => (
                current
                && current.nodeId === fresh.nodeId
                && current.projectId === fresh.projectId
                  ? fresh
                  : current
              ));
            }
          })
          .catch(() => {
            /* keep the cached preview if revalidation fails */
          });
      }
      return true;
    },
    [applyDocumentOpenLayout, beginProject, previewMode, previewPolicy, pushWorkspaceRoute, selectedProjectId]
  );

  // The status that follows an open replaces "Opened …", so it says the sidebar sentence once in its place.
  const takeSidebarHiddenByOpen = useCallback((nodeId: number) => {
    if (sidebarHiddenByOpenNodeRef.current !== nodeId) return false;
    sidebarHiddenByOpenNodeRef.current = null;
    return true;
  }, []);

  const revealNodeInLoadedTree = useCallback(async (projectId: number, nodeId: number) => {
    try {
      const revealed = await revealProjectNode(projectId, nodeId);
      if (!revealed) {
        if (pendingTreeRevealRef.current?.projectId === projectId && pendingTreeRevealRef.current.nodeId === nodeId) {
          pendingTreeRevealRef.current = null;
        }
        return false;
      }
      if (pendingTreeRevealRef.current?.projectId === projectId && pendingTreeRevealRef.current.nodeId === nodeId) {
        pendingTreeRevealRef.current = null;
      }
      window.requestAnimationFrame(() => {
        window.requestAnimationFrame(() => {
          document.querySelector<HTMLElement>(`[data-tree-node-id="${nodeId}"]`)
            ?.scrollIntoView({ block: "nearest", inline: "nearest" });
        });
      });
      setStatusText(statusWithSidebarNote("Opened it and showed where it is in Files.", takeSidebarHiddenByOpen(nodeId)));
      return true;
    } catch (error) {
      setStatusText(statusWithSidebarNote(
        `The file opened, but Code Hangar couldn't show its folder: ${presentBackendError(error).reason}.`,
        takeSidebarHiddenByOpen(nodeId)
      ));
      return false;
    }
  }, [revealProjectNode, takeSidebarHiddenByOpen]);

  const openDocumentHit = useCallback(async (nodeId: number, projectId: number) => {
    const targetProject = displayedProjects.find((project) => project.id === projectId);
    if (!targetProject) {
      setStatusText("That file belongs to a project that's no longer in Code Hangar's list.");
      return;
    }
    await openNode(nodeId, { projectId, allowProjectSwitch: true });
  }, [displayedProjects, openNode]);

  const openNodeInTree = useCallback(async (
    nodeId: number,
    options?: OpenNodeOptions & { projectId?: number | null }
  ) => {
    const targetProjectId = options?.projectId ?? selectedProjectId;
    if (targetProjectId) pendingTreeRevealRef.current = { projectId: targetProjectId, nodeId };
    const opened = await openNode(nodeId, options);
    if (!opened) {
      if (pendingTreeRevealRef.current?.projectId === targetProjectId && pendingTreeRevealRef.current.nodeId === nodeId) {
        pendingTreeRevealRef.current = null;
      }
      return;
    }
    if (
      targetProjectId
      && targetProjectId === selectedProjectId
      && projectWorkspace.loadStatus === "ready"
    ) {
      await revealNodeInLoadedTree(targetProjectId, nodeId);
    }
  }, [openNode, projectWorkspace.loadStatus, revealNodeInLoadedTree, selectedProjectId]);

  const openShellFileImmediately = useCallback(async (
    target: OpenTargetPreparation,
    preparedPreview?: FilePreview,
    provisional = false,
    foreground = true,
    modeOverride?: PreviewMode
  ) => {
    const requestedMode = modeOverride ?? shellPreviewMode(target.inputPath);
    // A privacy change while this read runs bumps selectionSeq; its answer must not be cached.
    const selectionAtStart = selectionSeq.current;
    let nextPreview = preparedPreview ?? await api.openTargetPreview(
        target.projectId,
        target.inputPath,
        requestedMode,
        previewPolicy
      );
    const transientKey = `${target.projectId}:${normalizeProjectRootPath(target.inputPath)}`;
    if (nextPreview.nodeId <= 0) {
      let transientNodeId = transientShellNodeIdsRef.current.get(transientKey);
      if (transientNodeId == null) {
        transientNodeId = nextTransientShellNodeIdRef.current;
        nextTransientShellNodeIdRef.current -= 1;
        transientShellNodeIdsRef.current.set(transientKey, transientNodeId);
      }
      nextPreview = { ...nextPreview, nodeId: transientNodeId };
    } else {
      transientShellNodeIdsRef.current.delete(transientKey);
    }
    if (!provisional) {
      transientShellNodeIdsRef.current.delete(`-1:${normalizeProjectRootPath(target.inputPath)}`);
    }
    // A private body shown under the old policy is never cached: reopening it must ask again.
    const cacheable = nextPreview.nodeId > 0 && selectionSeq.current === selectionAtStart && !nextPreview.wasRevealed;
    const sidebarHiddenByOpen = foreground && documentOpenHidesSidebarRef.current;
    if (foreground) {
      const openSelectionSeq = selectionSeq.current + 1;
      selectionSeq.current = openSelectionSeq;
      setPreviewSession(null);
      setFolderExplanation(null);
      setRelationships(null);
      setRelationshipsMembership(null);
      setRelationshipsLoading(false);
      setFileOrphanLoading(false);
      manualPreviewClearProjectRef.current = null;
      if (!provisional) {
        pushWorkspaceRoute({
          primaryView: "project",
          projectView: "files",
          rightPaneView: "inspector",
          selectedProjectId: target.projectId
        });
      }
      setPrimaryView("project");
      setProjectView("files");
      setRightPaneView("inspector");
      applyDocumentOpenLayout();
      setPreviewMode(requestedMode);
      // Shell attachment can follow a provisional -1 selection while this
      // callback still captures the project that was selected before opening.
      if (target.projectId !== selectedProjectIdRef.current) {
        selectedProjectIdRef.current = target.projectId;
        beginProject(target.projectId);
        setSelectedProjectId(target.projectId);
      }
      setPreview((current) => {
        if (current?.projectId !== -1 && shouldRecordFileHistoryEntry(current, nextPreview)) {
          setBackStack((stack) => appendFileHistoryEntry(stack, current, nextPreview));
          setForwardStack([]);
        }
        return nextPreview;
      });
    }
    setTabs((current) => {
      // A newer Explorer destination replaces the older provisional tab;
      // indexed tabs from the normal workspace remain available.
      const base = provisional ? current.filter((tab) => tab.projectId !== -1) : current;
      const samePathIndex = base.findIndex((tab) =>
        (tab.projectId === nextPreview.projectId || (!provisional && tab.projectId === -1))
        && normalizeProjectRootPath(tab.path) === normalizeProjectRootPath(nextPreview.path)
      );
      const nextTab = {
        nodeId: nextPreview.nodeId,
        projectId: nextPreview.projectId,
        label: nextPreview.displayName,
        path: nextPreview.path
      };
      if (samePathIndex >= 0) {
        // Reopening an existing file briefly adds a provisional tab. Promote
        // one match and remove the other instead of retaining duplicate tabs.
        const retained = base.filter((tab, index) => index === samePathIndex || !(
          (tab.projectId === nextPreview.projectId || (!provisional && tab.projectId === -1))
          && normalizeProjectRootPath(tab.path) === normalizeProjectRootPath(nextPreview.path)
        ));
        return retained.map((tab) => tab === base[samePathIndex] ? nextTab : tab);
      }
      return [...base, nextTab].slice(-8);
    });
    if (cacheable) {
      previewCacheRef.current.set(`${nextPreview.projectId}:${nextPreview.nodeId}:${requestedMode}`, nextPreview);
    }
    if (foreground) {
      setStatusText(statusWithSidebarNote(
        nextPreview.state === "blocked"
          ? "This file is hidden to protect private data."
          : `Opened ${displayLocalPath(target.inputPath)}. Its project is being updated in the background.`,
        sidebarHiddenByOpen
      ));
    }
    return nextPreview;
  }, [applyDocumentOpenLayout, beginProject, previewPolicy, pushWorkspaceRoute]);

  const openWorkspaceTab = useCallback(async (
    nodeId: number,
    options?: OpenNodeOptions,
    tabHint?: OpenTab
  ) => {
    const tab = tabHint ?? tabs.find((candidate) => candidate.nodeId === nodeId);
    if (nodeId > 0) {
      await openNode(nodeId, {
        ...options,
        projectId: options?.projectId ?? tab?.projectId
      });
      return;
    }
    if (!tab) return;
    const expectedSeq = selectionSeq.current + 1;
    selectionSeq.current = expectedSeq;
    const requestedMode = shellPreviewMode(tab.path);
    try {
      const direct = await api.openTargetPreview(tab.projectId, tab.path, requestedMode, previewPolicy);
      if (expectedSeq !== selectionSeq.current) return;
      const nextPreview = direct.nodeId <= 0 ? { ...direct, nodeId: tab.nodeId } : direct;
      if (nextPreview.nodeId > 0) {
        transientShellNodeIdsRef.current.delete(`${tab.projectId}:${normalizeProjectRootPath(tab.path)}`);
      }
      const sidebarHiddenByOpen = documentOpenHidesSidebarRef.current;
      pushWorkspaceRoute({
        primaryView: "project",
        projectView: "files",
        rightPaneView: "inspector",
        selectedProjectId: tab.projectId
      });
      setPrimaryView("project");
      setProjectView("files");
      setRightPaneView("inspector");
      applyDocumentOpenLayout();
      setPreviewMode(requestedMode);
      if (tab.projectId !== selectedProjectId) {
        beginProject(tab.projectId);
        setSelectedProjectId(tab.projectId);
      }
      setPreview(nextPreview);
      setTabs((current) => current.map((candidate) => candidate.nodeId === tab.nodeId
        ? {
            nodeId: nextPreview.nodeId,
            projectId: nextPreview.projectId,
            label: nextPreview.displayName,
            path: nextPreview.path
          }
        : candidate));
      setStatusText(statusWithSidebarNote(
        `Opened ${nextPreview.displayName}${nextPreview.nodeId > 0 ? "" : " while Code Hangar adds it to its list"}.`,
        sidebarHiddenByOpen
      ));
    } catch (error) {
      if (expectedSeq === selectionSeq.current) {
        setStatusText(backendErrorLine(error, `reopen ${tab.label}`));
      }
    }
  }, [applyDocumentOpenLayout, beginProject, openNode, previewPolicy, pushWorkspaceRoute, selectedProjectId, tabs]);

  const waitForShellOpenScan = useCallback((jobId: string) => {
    const existing = shellScanWaitersRef.current.get(jobId);
    if (existing) return existing;
    const waiter = (async () => {
      try {
        while (true) {
          const status = await api.scanStatus(jobId);
          setScanStatus(status);
          if (!shellScanIsPending(status)) return status;
          await delay(document.hidden ? 1_200 : 350);
        }
      } finally {
        shellScanWaitersRef.current.delete(jobId);
      }
    })();
    shellScanWaitersRef.current.set(jobId, waiter);
    return waiter;
  }, [setScanStatus]);

  const refreshShellProjectDiscovery = useCallback(async () => {
    setSessionInventoryRefreshing(true);
    setSessionInventoryError(null);
    try {
      const report = await api.projectDiscoveryReport(500, true, true, false, 0);
      if (!discoveryHasUserRequestRef.current) setProjectDiscoveryReport(report);
      setSessionInventory(report.sessions);
      setSessionInventoryState(sessionInventoryReportState(report));
    } catch (error) {
      setSessionInventoryState((current) => current === "fresh" || current === "partial" || current === "cached" ? "cached" : "unavailable");
      setSessionInventoryError(presentBackendError(error).reason);
      throw error;
    } finally {
      setSessionInventoryRefreshing(false);
    }
  }, []);

  const requestShellOpenChoice = useCallback((
    inspection: OpenTargetInspection,
    sequence: number
  ) => (
    new Promise<ShellOpenChoice>((resolve) => {
      shellOpenChoiceResolverRef.current?.resolve("cancel");
      shellOpenChoiceResolverRef.current = { sequence, resolve };
      setShellOpenChoice(inspection);
    })
  ), []);

  const finishShellOpenChoice = useCallback((choice: ShellOpenChoice) => {
    const pending = shellOpenChoiceResolverRef.current;
    shellOpenChoiceResolverRef.current = null;
    setShellOpenChoice(null);
    pending?.resolve(choice);
  }, []);

  const disposeShellViewerResources = useCallback(async (session: ShellViewerSession) => {
    await disposeShellViewerSafely(session, {
      scanStatus: api.scanStatus,
      scanCancel: api.scanCancel,
      waitForScan: waitForShellOpenScan,
      discardInvestigation: api.discardInvestigation
    });
  }, [waitForShellOpenScan]);

  const queueShellViewerDisposal = useCallback((session: ShellViewerSession) => {
    const existing = shellViewerDisposalsRef.current.get(session.rootId);
    if (existing) return existing;
    const pending = disposeShellViewerResources(session).finally(() => {
      if (shellViewerDisposalsRef.current.get(session.rootId) === pending) {
        shellViewerDisposalsRef.current.delete(session.rootId);
      }
    });
    shellViewerDisposalsRef.current.set(session.rootId, pending);
    return pending;
  }, [disposeShellViewerResources]);

  const closeShellViewerSession = useCallback(async (
    session: ShellViewerSession,
    announce: boolean
  ) => {
    if (!session.ready || shellViewerClosing) return false;
    setShellViewerClosing(true);
    const closeGeneration = shellViewerCloseGenerationRef.current + 1;
    shellViewerCloseGenerationRef.current = closeGeneration;
    const closeIntentGeneration = invalidateShellOpenIntent();
    selectionSeq.current += 1;
    const retiredViewer = shellViewerRetirementRef.current
      && shellViewerRetirementRef.current.rootId !== session.rootId
        ? shellViewerRetirementRef.current
        : null;
    if (shellViewerRetirementRef.current) {
      shellViewerRetirementRef.current = null;
    }
    if (shellViewerRef.current?.rootId === session.rootId) {
      shellViewerRef.current = null;
      setShellViewer(null);
    }
    // Viewer dismissal is a complete local UI transition before cancellation,
    // discard or catalog refresh can block/fail. A later shell request therefore
    // cannot be covered by this close operation's eventual DB response.
    setProjects((current) => current.filter((project) => (
      project.id !== session.project.id && project.id !== -1
    )));
    setTabs((current) => current.filter((tab) => (
      tab.projectId !== session.project.id && tab.projectId !== -1
    )));
    setPreview((current) => current
      && (current.projectId === session.project.id || current.projectId === -1)
        ? null
        : current);
    transientShellNodeIdsRef.current.clear();
    beginProject(null);
    setSelectedProjectId(null);
    setBackStack([]);
    setForwardStack([]);
    showOverview({ preserveShellIntent: true });

    const closeStillOwnsUi = () => (
      shellViewerCloseGenerationRef.current === closeGeneration
      && shellOpenIntentGenerationRef.current === closeIntentGeneration
      && shellViewerRef.current === null
    );
    try {
      await queueShellViewerDisposal(session);
      if (retiredViewer) await queueShellViewerDisposal(retiredViewer);
      await Promise.all([...shellViewerDisposalsRef.current.values()]);
      const loaded = await api.projectsListLite().catch(() => (
        projects.filter((project) => project.id !== session.project.id && project.id !== -1)
      ));
      if (closeStillOwnsUi()) {
        setProjects(loaded);
        setProjectsFromCache(false);
      }
      if (announce && closeStillOwnsUi()) {
        setStatusText(session.rootId <= 0
          ? "Viewer closed. The file wasn't changed."
          : session.temporary
          ? "Viewer closed. Code Hangar forgot its temporary details; your files weren't changed."
          : "Viewer closed. Back to your projects.");
      }
      return true;
    } catch (error) {
      if (announce && closeStillOwnsUi()) {
        setStatusText(backendErrorLine(error, "close Viewer cleanly", { unchanged: "Your files weren't changed." }));
      }
      return false;
    } finally {
      setShellViewerClosing(false);
    }
  }, [beginProject, invalidateShellOpenIntent, projects, queueShellViewerDisposal, shellViewerClosing, showOverview]);

  const waitForShellInventory = useCallback(async () => {
    while (true) {
      const status = await api.startupStatus();
      if (status.state === "ready") return;
      if (status.state === "failed") throw new Error(status.message);
      await delay(80);
    }
  }, []);
  viewerCheckPathRef.current = async (path) => {
    try {
      await waitForShellInventory();
    } catch {
      return { status: "unavailable" };
    }
    const inspection = await api.inspectOpenTarget(path);
    return inspection.knownProjectRoot
      ? { status: "inProject", projectRoot: inspection.knownProjectRoot }
      : { status: "outside" };
  };

  // Viewer: a file or folder opened from outside your projects has its own
  // surface and state. Closing it returns to the workspace exactly as it was,
  // because the workspace was never changed. Unsaved Viewer changes ask first.
  const closeStandaloneViewer = useCallback(async (options?: { blockedMessage?: string; closedMessage?: string | null }) => {
    // Changes already kept as a draft stay in Code Hangar's data folder.
    if (viewerUnkeptCount > 0) {
      const discard = await requestConfirm(viewerExitQuestion(viewerUnkeptCount, viewerUnkeptNames), {
        confirmLabel: "Discard and close",
        cancelLabel: "Keep editing",
        tone: "danger"
      });
      if (!discard) {
        if (options?.blockedMessage) setStatusText(options.blockedMessage);
        return false;
      }
    }
    exitViewer();
    if (options?.closedMessage !== null) setStatusText(options?.closedMessage ?? VIEWER_CLOSED_STATUS);
    return true;
  }, [exitViewer, requestConfirm, viewerUnkeptCount, viewerUnkeptNames]);

  // In-app picks (Open a file in Viewer…, Open another file…) go through the
  // same lane as Windows: a path in one of your projects opens there.
  const enqueueOpenRequests = useCallback((paths: readonly string[]) => {
    if (paths.length === 0) return;
    inAppOpenQueueRef.current.push(...paths);
    shellOpenLatestRequestSequenceRef.current = Math.max(
      shellOpenLatestRequestSequenceRef.current,
      shellOpenRequestSequenceRef.current + 1
    );
    invalidateShellOpenIntent();
    if (shellOpenProcessingRef.current) shellOpenRerunRef.current = true;
    setShellOpenRevision((revision) => revision + 1);
  }, [invalidateShellOpenIntent]);

  const openFileInViewerPicker = useCallback(async () => {
    const path = await standaloneApi.pickFile();
    if (path) enqueueOpenRequests([path]);
  }, [enqueueOpenRequests]);

  const openFolderInViewerPicker = useCallback(async () => {
    const folder = await standaloneApi.pickFolder();
    if (!folder) return;
    try {
      // A folder inside one of your projects opens there; any other folder is listed in Viewer.
      const inspection = await api.inspectOpenTarget(folder);
      if (inspection.knownProjectRoot) {
        enqueueOpenRequests([folder]);
        return;
      }
      openFolderInViewer(inspection.inputPath);
      setStatusText(viewerOpenStatus(inspection.inputPath));
    } catch (error) {
      setStatusText(backendErrorLine(error, "open this folder in Viewer", { unchanged: "Nothing was added." }));
    }
  }, [enqueueOpenRequests, openFolderInViewer]);

  const previewShellOpenPath = useCallback(async (
    sequence: number,
    path: string,
    batchId = 0
  ): Promise<PendingShellOpenRequest> => {
    const intentGeneration = shellOpenIntentGenerationRef.current;
    shellOpenHasPriorityRef.current = true;
    setQuickOpenVisible(false);
    setCommandVisible(false);
    setAddProjectsVisible(false);
    // The opened file replaces a replay's screen, but examples the replay showed
    // are still hidden again, as they were saved.
    const replayOrigin = tourReplayOriginRef.current;
    tourReplayOriginRef.current = null;
    if (replayOrigin?.demoPreference !== undefined) setShowDemoProjects(replayOrigin.demoPreference);
    setTourMode(null);
    setBackgroundStatus(`Opening ${displayLocalPath(path)} from Windows.`);
    let directFileOpen = false;
    let preInspected: OpenTargetInspection | null = null;
    const initialSelectionSequence = selectionSeq.current;
    const previewRequestOwnsFocus = () => shellOpenPreviewReadOwnsFocus(
      sequence,
      shellOpenLatestRequestSequenceRef.current,
      intentGeneration,
      shellOpenIntentGenerationRef.current,
      initialSelectionSequence,
      selectionSeq.current
    );
    try {
      if (inventoryReadyRef.current) {
        // The list is open: one read-only check first, so a file in one of your
        // projects goes straight to that project and never flashes in Viewer.
        preInspected = await api.inspectOpenTarget(path);
        if (inspectedRoute(preInspected) === "viewer") {
          // An unknown file, already known to be outside your projects.
          openInViewer({ path: preInspected.inputPath, resolved: true, seq: sequence, focus: previewRequestOwnsFocus(), mode: shellPreviewMode(path) });
          setStatusText(viewerOpenStatus(preInspected.inputPath));
          directFileOpen = true;
        }
      } else {
        // Cold-start path: reading the one explicitly requested file needs no
        // database, project, scan or Recent item. It is painted in Viewer at
        // once, marked unchecked: no editing and no "Add its folder" until the
        // list says whether it belongs to one of your projects.
        const direct = previewRequestOwnsFocus()
          ? await api.openLocalFilePreview(path, shellPreviewMode(path))
          : null;
        if (direct) {
          openInViewer({ path: direct.inputPath, firstFrame: direct.preview, resolved: false, seq: sequence, focus: previewRequestOwnsFocus(), mode: shellPreviewMode(path) });
          setStatusText(viewerOpenStatus(direct.inputPath));
          directFileOpen = true;
          setStartupProgress({
            active: false,
            label: "File open",
            detail: "Code Hangar is checking whether this file is in one of your projects.",
            progress: 100
          });
        }
      }
    } catch (error) {
      if (sequence === shellOpenLatestRequestSequenceRef.current) {
        // Retries on its own: the plain reason plus that fact, never the presenter's "try again".
        setStatusText(`Couldn't show a preview of this item yet: ${presentBackendError(error).reason}. Code Hangar is still reading it in the background.`);
      }
    }
    return {
      sequence,
      path,
      batchId,
      directFileOpen,
      preInspected,
      previewSelectionSequence: selectionSeq.current,
      intentGeneration
    };
  }, [openInViewer]);

  const reconcileShellOpenPath = useCallback(async (request: PendingShellOpenRequest) => {
    const { sequence, path, batchId, directFileOpen, preInspected, previewSelectionSequence, intentGeneration } = request;
    let ownedSelectionSequence = previewSelectionSequence;
    const requestOwnsFocus = () => shellOpenRequestOwnsFocus(
      sequence,
      shellOpenLatestRequestSequenceRef.current,
      ownedSelectionSequence,
      selectionSeq.current,
      intentGeneration,
      shellOpenIntentGenerationRef.current
    );
    // Every path of one Explorer event gets a visible result; only focus follows
    // the latest one. A path superseded by a batch-mate still opens, in the
    // background. One superseded by the person's own navigation doesn't.
    const stillWanted = () => requestOwnsFocus() || batchOwnership(
      sequence,
      shellOpenLatestRequestSequenceRef.current,
      batchId,
      shellOpenBatchIdRef.current,
      intentGeneration !== shellOpenIntentGenerationRef.current
    ) === "background";
    let claimedForeground = false;
    try {
      try {
        await waitForShellInventory();
      } catch (error) {
        if (directFileOpen) {
          // The file stays readable in Viewer. Without the list, editing stays off.
          markViewerListUnavailable();
          return;
        }
        throw error;
      }
      // A file already shown in Viewer is always checked, so it is never dropped.
      const shownInViewer = isOpenInViewer(path);
      if (!stillWanted() && !shownInViewer) return;
      const inspection = preInspected ?? await api.inspectOpenTarget(path);
      const route = inspectedRoute(inspection);
      if (route === "viewer") {
        // An unknown file stays in Viewer, now confirmed outside your projects.
        // No preparation, no scan and no Recent item: nothing is added.
        markViewerResolved(path);
        markViewerResolved(inspection.inputPath);
        if (!shownInViewer && !isOpenInViewer(inspection.inputPath) && stillWanted()) {
          openInViewer({ path: inspection.inputPath, resolved: true, seq: sequence, focus: requestOwnsFocus() });
          setStatusText(viewerOpenStatus(inspection.inputPath));
        }
        return;
      }
      let openMode: ShellOpenMode = "known";
      let manualRoot: string | null = null;
      if (route === "ask") {
        if (!requestOwnsFocus()) return;
        const choice = await requestShellOpenChoice(inspection, sequence);
        if (!requestOwnsFocus()) return;
        const next = folderChoiceRoute(choice);
        if (next === "cancel") {
          if (sequence === shellOpenLatestRequestSequenceRef.current) {
            setStatusText("Cancelled. Nothing was added or scanned.");
          }
          return;
        }
        if (next === "viewer-folder") {
          // Read it in Viewer: listed one level at a time on request. No root,
          // no scan and nothing added to your projects.
          openFolderInViewer(inspection.inputPath, sequence);
          setStatusText(viewerOpenStatus(inspection.inputPath));
          return;
        }
        openMode = choice === "manual" ? "manual" : "automatic";
        if (openMode === "manual") {
          manualRoot = await api.pickFolder("Choose the project folder that contains this item");
          if (!requestOwnsFocus()) return;
          if (!manualRoot) {
            if (sequence === shellOpenLatestRequestSequenceRef.current) {
              setStatusText("Cancelled. Nothing was added or scanned.");
            }
            return;
          }
        }
      }

      // A path in one of your projects opens there, exactly as that project is.
      // Its Viewer tab from the first frame closes, and the mode it showed is
      // kept, so a Source choice made while checking survives the move.
      // Unsaved Viewer changes are never dropped silently: the person chooses.
      const unsavedInViewer = viewerHasUnsavedChanges(path) || viewerHasUnsavedChanges(inspection.inputPath);
      if (unsavedInViewer) {
        const fileName = viewerFileName(inspection.inputPath);
        const projectName = viewerFileName(inspection.knownProjectRoot ?? inspection.inputPath);
        // Name the files whose changes would go: in a folder that tells letter case
        // apart, the unsaved tab may be notes.md while Notes.md is the one opening.
        const unsavedNames = [...new Set([
          ...viewerUnsavedFileNames(viewerStateRef.current, path),
          ...viewerUnsavedFileNames(viewerStateRef.current, inspection.inputPath)
        ])];
        const discard = await requestConfirm(viewerHandOffQuestion(unsavedNames.length > 0 ? unsavedNames : fileName, projectName), {
          confirmLabel: "Discard and open in project",
          cancelLabel: "Keep my changes",
          tone: "danger"
        });
        if (!discard) {
          setStatusText(viewerHandOffKept(fileName, projectName));
          return;
        }
      }
      const viewerMode = handOffFromViewer(path, { discardChanges: unsavedInViewer }) ?? handOffFromViewer(inspection.inputPath, { discardChanges: unsavedInViewer });
      const handedOff = viewerMode !== null;
      if (!stillWanted() && !handedOff) return;
      const target = await api.prepareOpenTarget(path, openMode, manualRoot, performanceMode);
      // A paused project stays paused: it is opened, never scanned or re-enabled.
      const scanPaused = Boolean((target as OpenTargetPreparation & { scanPaused?: boolean }).scanPaused);
      if (!stillWanted() && !handedOff) return;
      let openedPreview: FilePreview | null = null;
      if (target.targetKind === "file") {
        const requestedMode: PreviewMode = viewerMode === null
          ? shellPreviewMode(target.inputPath)
          : viewerMode === "rendered" ? "rendered" : "source";
        const attachedPreview = await api.openTargetPreview(
          target.projectId,
          target.inputPath,
          requestedMode,
          previewPolicy
        );
        if (!stillWanted() && !handedOff) return;
        claimedForeground = requestOwnsFocus();
        const attachedSelectionSequence = ownedSelectionSequence + (claimedForeground ? 1 : 0);
        openedPreview = await openShellFileImmediately(
          target,
          attachedPreview,
          false,
          claimedForeground,
          requestedMode
        );
        // The prepared preview synchronously makes one owned selection. Do not
        // adopt an arbitrary later sequence: user navigation must still win.
        ownedSelectionSequence = attachedSelectionSequence;
        if (claimedForeground) {
          // Publish the project in the same commit as the selected file, so the
          // catalog-integrity effect doesn't clear the just-opened document.
          const immediateProject: ProjectSummary = {
            id: target.projectId,
            name: displayLocalPath(target.projectRoot).split(/[\\/]/).at(-1) || "Project",
            path: target.projectRoot,
            source: "shell",
            contextCount: 0,
            pinned: false,
            scanState: "outdated",
            scanRootId: target.rootId,
            isCurrent: false,
            app: null,
            apps: []
          };
          setProjects((current) => {
            const withoutProvisional = current.filter((project) => project.id !== -1);
            return withoutProvisional.some((project) => project.id === target.projectId)
              ? withoutProvisional
              : [...withoutProvisional, immediateProject];
          });
          // The document is the requested destination, not a startup detail.
          setStartupProgress({
            active: false,
            label: "File open",
            detail: "Code Hangar is updating this project's file list in the background.",
            progress: 100
          });
          // Commit the React state to a real WebView frame before allowing any
          // secondary read, recent-history write or scan worker to start.
          await afterFirstPaint();
        }
        if (openedPreview.nodeId > 0) {
          // Recent history is secondary to reading. It may revalidate the
          // indexed file, but only after the requested document has painted.
          void api.filePreview(
            openedPreview.nodeId,
            requestedMode,
            true,
            previewPolicy,
            openedPreview.projectId
          ).catch(() => undefined);
        }
      }
      // Folder preparation has no direct preview call to establish ownership.
      if (target.targetKind === "folder") claimedForeground = requestOwnsFocus();
      // The requested file is already visible. Resolve only this one cheap DB
      // row before returning control to the UI; project catalogs, roots,
      // discovery and the full tree are deliberately background work.
      const detail = await api.projectGet(target.projectId);
      if (!detail) throw new Error("Code Hangar prepared the folder but couldn't open it yet. Try opening it again.");
      claimedForeground = requestOwnsFocus();
      setProjects((current) => {
        const base = claimedForeground
          ? current.filter((project) => project.id !== -1)
          : current;
        const existingIndex = base.findIndex((project) => project.id === detail.id);
        if (existingIndex < 0) return [...base, detail];
        return base.map((project, index) => index === existingIndex ? detail : project);
      });
      setProjectsFromCache(false);
      const projectName = detail.name
        || displayLocalPath(target.projectRoot).split(/[\\/]/).at(-1)
        || "project";

      // Root-list reconciliation is metadata-only, but it is not needed to read
      // the file. Keep it off the latency path as well.
      void api.rootsList().then(setRoots).catch(() => undefined);

      if (target.targetKind === "folder" && claimedForeground) {
        selectProject(target.projectId, { preserveShellIntent: true });
        // This synchronous selection belongs to this request. Track its new
        // sequence so our own project switch does not cancel the pending scan.
        ownedSelectionSequence = selectionSeq.current;
        setProjectView("files");
        setStatusText(scanPaused
          ? openedProjectStatus(projectName, projectName, true) ?? ""
          : `Opened ${projectName} from File Explorer. Code Hangar is scanning it now; scanning only reads your files.`);
      }
      if (claimedForeground && viewerStateRef.current.session) {
        setStatusText(`${viewerFileName(target.inputPath)} is open in its project, ${projectName}. Exit Viewer to see it.`);
      }

      // A paused project keeps its setting: nothing is scanned and no AI
      // conversations are looked up for it.
      if (scanPaused) {
        if (claimedForeground && target.targetKind === "file") {
          setStatusText(openedProjectStatus(viewerFileName(target.inputPath), projectName, true) ?? "");
        }
        return;
      }

      // Preparation may already have completed, but a superseded request must
      // never start scan work or later compete with the active request.
      if (!requestOwnsFocus()) return;

      let shellScanJobId = target.scanJobId ?? null;
      let scanStartedHere = false;
      let scanStartWarning: string | null = null;
      if (!shellScanJobId) {
        try {
          // For files, `openShellFileImmediately` has rendered and yielded
          // before this command can create any scan worker.
          const scanStart = await api.startOpenTargetScan(target.rootId, performanceMode);
          shellScanJobId = scanStart.jobId;
          scanStartedHere = scanStart.startedHere;
        } catch (error) {
          scanStartWarning = `${presentBackendError(error).reason}.`;
        }
      }
      if (!requestOwnsFocus()) {
        if (scanStartedHere && shellScanJobId) {
          try {
            const staleStatus = await api.scanStatus(shellScanJobId);
            if (shellScanIsPending(staleStatus)) {
              await api.scanCancel(shellScanJobId);
              await waitForShellOpenScan(shellScanJobId);
            }
          } catch {
            // Best effort only for a job atomically admitted for this request.
          }
        }
        return;
      }

      if (shellScanJobId) {
        const jobId = shellScanJobId;
        // Crucial latency boundary: nothing below is awaited by shell-open. The
        // requested file is already visible; inventory, tree and app/session
        // correlation converge in the background.
        void (async () => {
          let refreshWarning: string | null = null;
          try {
            const finalStatus = await waitForShellOpenScan(jobId);
            if (!requestOwnsFocus()) return;
            if (shellScanFailedToOpen(finalStatus) || finalStatus.state === "partial") {
              refreshWarning = `${presentBackendMessage(finalStatus.error ?? finalStatus.message).reason}.`;
            }
            const [refreshedProjects, refreshedRoots] = await Promise.all([
              api.projectsListLite(),
              api.rootsList()
            ]);
            if (!requestOwnsFocus()) return;
            setProjects(refreshedProjects);
            setProjectsFromCache(false);
            setRoots(refreshedRoots);

            if (target.targetKind === "file" && !shellScanFailedToOpen(finalStatus)) {
              const nodeId = await api.resolveOpenTarget(target.projectId, target.inputPath);
              if (!requestOwnsFocus()) return;
              if (nodeId != null) {
                // Read the mode on screen now, not the one the open started with:
                // a Source choice made meanwhile must not flip back to Rendered.
                const lateMode: PreviewMode = previewModeRef.current === "rendered" ? "rendered" : "source";
                const fresh = await api.filePreview(nodeId, lateMode, true, previewPolicy, target.projectId);
                if (!requestOwnsFocus()) return;
                const stillSameMode = (previewModeRef.current === "rendered") === (lateMode === "rendered");
                transientShellNodeIdsRef.current.delete(`${target.projectId}:${normalizeProjectRootPath(target.inputPath)}`);
                previewCacheRef.current.set(`${target.projectId}:${nodeId}:${lateMode}`, fresh);
                setPreview((current) => current
                  && current.projectId === target.projectId
                  && normalizeProjectRootPath(current.path) === normalizeProjectRootPath(target.inputPath)
                  ? stillSameMode ? fresh : { ...current, nodeId }
                  : current);
                setTabs((current) => current.map((tab) =>
                  tab.projectId === target.projectId
                  && normalizeProjectRootPath(tab.path) === normalizeProjectRootPath(target.inputPath)
                    ? { nodeId, projectId: target.projectId, label: fresh.displayName, path: fresh.path }
                    : tab
                ));
              } else {
                refreshWarning = "the scan left it out of this project's file list.";
              }
            }

            if (!requestOwnsFocus()) return;
            if (selectedProjectIdRef.current === target.projectId) {
              await loadProjectData(target.projectId, false);
            }

            if (!shellDiscoveryRefreshJobsRef.current.has(jobId)) {
              shellDiscoveryRefreshJobsRef.current.add(jobId);
              try {
                await refreshShellProjectDiscovery();
              } catch (error) {
                refreshWarning = `the AI conversation list didn't update (${presentBackendError(error).reason}).`;
              } finally {
                shellDiscoveryRefreshJobsRef.current.delete(jobId);
              }
            }

            if (selectedProjectIdRef.current === target.projectId) {
              setStatusText(refreshWarning
                ? `${target.targetKind === "file" ? "The file is open" : `Opened ${projectName}`}, but Code Hangar couldn't finish updating it: ${refreshWarning}`
                : `${target.targetKind === "file" ? displayLocalPath(target.inputPath) : projectName} is open, and its project and AI conversations are up to date.`);
            }
          } catch (error) {
            if (selectedProjectIdRef.current === target.projectId) {
              setStatusText(`${target.targetKind === "file" ? "The file is still open" : `Opened ${projectName}`}, but Code Hangar couldn't finish updating it: ${presentBackendError(error).reason}.`);
            }
          }
        })();
      } else if (scanStartWarning && claimedForeground) {
        setStatusText(target.targetKind === "file"
          ? `The file is open, but the scan of its project couldn't start: ${scanStartWarning}`
          : `Opened ${projectName}, but its scan couldn't start: ${scanStartWarning}`);
      }
    } catch (error) {
      // A file still being checked never waits for ever: it stays readable, with editing off.
      if (directFileOpen || isOpenInViewer(path)) markViewerCheckFailed(path);
      if (claimedForeground || requestOwnsFocus()) {
        setStatusText(directFileOpen
          ? `The file is open, but Code Hangar couldn't check it against your projects: ${presentBackendError(error).reason}.`
          : backendErrorLine(error, "open this item"));
      }
    } finally {
      if (sequence === shellOpenLatestRequestSequenceRef.current) setBackgroundStatus(null);
    }
  }, [handOffFromViewer, isOpenInViewer, loadProjectData, markViewerCheckFailed, markViewerListUnavailable, markViewerResolved, openFolderInViewer, openInViewer, openShellFileImmediately, performanceMode, previewPolicy, refreshShellProjectDiscovery, requestConfirm, requestShellOpenChoice, selectProject, viewerHasUnsavedChanges, viewerStateRef, waitForShellInventory, waitForShellOpenScan]);

  const drainShellOpenRequests = useCallback(async () => {
    if (!hasTauriRuntime()) return;
    if (shellOpenDrainPromiseRef.current) return shellOpenDrainPromiseRef.current;
    const drain = (async () => {
      shellOpenProcessingRef.current = true;
      const requests: PendingShellOpenRequest[] = [];
      try {
        while (true) {
          // In-app picks first, then everything Windows handed over.
          const picked = inAppOpenQueueRef.current.splice(0);
          const paths = picked.length > 0 ? picked : await api.shellOpenTakePending();
          if (paths.length === 0) break;
          // One Explorer event is one batch: every path in it opens, and only
          // focus follows the latest.
          const batchId = shellOpenBatchIdRef.current + 1;
          shellOpenBatchIdRef.current = batchId;
          const sequencedPaths = paths.map((path) => {
            const sequence = shellOpenRequestSequenceRef.current + 1;
            shellOpenRequestSequenceRef.current = sequence;
            shellOpenLatestRequestSequenceRef.current = sequence;
            return { sequence, path };
          });
          for (const request of sequencedPaths) {
            requests.push(await previewShellOpenPath(request.sequence, request.path, batchId));
          }
        }
        // Inventory attachment is deliberately a separate serial lane. A cold
        // DB or a folder-choice dialog can delay reconciliation, but it can no
        // longer hold up DB-independent previews from later Explorer events.
        for (const request of requests) {
          shellOpenReconcileTailRef.current = shellOpenReconcileTailRef.current
            .catch(() => undefined)
            .then(() => reconcileShellOpenPath(request));
        }
      } finally {
        shellOpenProcessingRef.current = false;
        if (shellOpenRerunRef.current) {
          shellOpenRerunRef.current = false;
          setShellOpenRevision((revision) => revision + 1);
        }
      }
    })();
    shellOpenDrainPromiseRef.current = drain;
    try {
      await drain;
    } finally {
      if (shellOpenDrainPromiseRef.current === drain) shellOpenDrainPromiseRef.current = null;
    }
  }, [previewShellOpenPath, reconcileShellOpenPath]);

  const updateShellIntegration = useCallback(async (markdown: boolean, contextMenu: boolean) => {
    setShellIntegrationBusy(true);
    setShellIntegrationError(null);
    try {
      const next = await api.shellIntegrationSet(markdown, contextMenu);
      setShellIntegration(next);
      setStatusText("Windows settings updated. Your project files didn't change.");
    } catch (error) {
      const message = backendErrorLine(error, "update the Windows settings");
      setShellIntegrationError(message);
      setStatusText(message);
    } finally {
      setShellIntegrationBusy(false);
    }
  }, []);

  const updateBackgroundStartup = useCallback(async (enabled: boolean) => {
    setShellIntegrationBusy(true);
    setShellIntegrationError(null);
    try {
      const next = await api.backgroundStartupSet(enabled);
      setShellIntegration(next);
      setStatusText(enabled
        ? "Code Hangar will start quietly when you sign in to Windows and keep your project list up to date."
        : "Code Hangar won't start with Windows. Closing the window still keeps it running in the tray until you choose Exit Code Hangar.");
    } catch (error) {
      const message = backendErrorLine(error, "change Start quietly with Windows");
      setShellIntegrationError(message);
      setStatusText(message);
    } finally {
      setShellIntegrationBusy(false);
    }
  }, []);

  const refreshProjectsInBackground = useCallback(async () => {
    setShellIntegrationBusy(true);
    setShellIntegrationError(null);
    setFoldersActionError(null);
    try {
      const jobId = await api.backgroundRefreshNow();
      if (jobId) {
        const status = await api.scanStatus(jobId);
        setScanStatus(status);
        setStatusText("Re-scanning your project folders in the background. You can keep working.");
      } else {
        setStatusText("Nothing to re-scan right now. Your active project folders are already being scanned, or they're missing or empty.");
      }
    } catch (error) {
      const message = backendErrorLine(error, "start the re-scan");
      setShellIntegrationError(message);
      setFoldersActionError(message);
      setStatusText(message);
    } finally {
      setShellIntegrationBusy(false);
    }
  }, [setFoldersActionError, setScanStatus]);

  const openWindowsDefaultApps = useCallback(async () => {
    setShellIntegrationBusy(true);
    setShellIntegrationError(null);
    try {
      await api.shellOpenDefaultApps();
      const next = await api.shellDefaultGuideDismiss();
      setShellIntegration(next);
      setStatusText("Windows Default Apps is open. To make Code Hangar the default for Markdown files, choose it there.");
    } catch (error) {
      const message = backendErrorLine(error, "open Windows Default Apps");
      setShellIntegrationError(message);
      setStatusText(message);
    } finally {
      setShellIntegrationBusy(false);
    }
  }, []);

  const dismissShellDefaultGuide = useCallback(async () => {
    try {
      setShellIntegration(await api.shellDefaultGuideDismiss());
    } catch (error) {
      setShellIntegrationError(backendErrorLine(error, "close this guide"));
    }
  }, []);

  useEffect(() => {
    if (!hasTauriRuntime()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen("shell-open-available", () => {
      // Invalidate a pending attachment at notification time, before the next
      // drain has even read the newer path from the native inbox.
      shellOpenLatestRequestSequenceRef.current = Math.max(
        shellOpenLatestRequestSequenceRef.current,
        shellOpenRequestSequenceRef.current + 1
      );
      invalidateShellOpenIntent();
      if (shellOpenProcessingRef.current) shellOpenRerunRef.current = true;
      setShellOpenRevision((revision) => revision + 1);
    }).then((release) => {
      if (disposed) release();
      else unlisten = release;
    }).catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [invalidateShellOpenIntent]);

  useEffect(() => {
    if (!hasTauriRuntime()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<string>("background-scan-started", (event) => {
      void api.scanStatus(event.payload)
        .then((status) => {
          if (!disposed) setScanStatus(status);
        })
        .catch(() => undefined);
    }).then((release) => {
      if (disposed) release();
      else unlisten = release;
    }).catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [setScanStatus]);

  // The project list comes with the AI app marks it had, without waiting for the apps' own
  // lists. When those turn out to say something else, the list is read once more.
  useEffect(() => {
    if (!hasTauriRuntime()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen("project-apps-changed", () => {
      const ticket = projectListOrderRef.current.issue();
      void api.projectsListLite()
        .then((loaded) => {
          // Viewer hides the list and reads it again when it closes.
          if (disposed || resettingRef.current || shellViewerRef.current) return;
          if (!projectListOrderRef.current.accept(ticket)) return;
          setProjects(loaded);
          setProjectsFromCache(false);
        })
        .catch(() => undefined);
    }).then((release) => {
      if (disposed) release();
      else unlisten = release;
    }).catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    // The first read of a shell-supplied file is DB-independent. Drain as soon
    // as the WebView is mounted; project attachment waits internally for the
    // encrypted inventory without delaying the document.
    void drainShellOpenRequests();
  }, [drainShellOpenRequests, shellOpenRevision]);

  useEffect(() => {
    if (!startupRouteResolved || !hasTauriRuntime()) return;
    void api.shellIntegrationStatus()
      .then(setShellIntegration)
      .catch((error) => setShellIntegrationError(backendErrorLine(error, "read the Windows settings")));
  }, [startupRouteResolved]);

  const loadSessionPreviewContent = useCallback(async (
    session: SessionDiscoveryCandidate,
    reveal: boolean,
    options: {
      maxBytes?: number;
      loadFull?: boolean;
      kind?: SessionPreviewLoadKind;
      preserveCurrent?: boolean;
    } = {}
  ) => {
    const requestSeq = sessionPreviewSeq.current + 1;
    sessionPreviewSeq.current = requestSeq;
    const loadKind = options.kind ?? (reveal ? "reveal" : "initial");
    setSessionPreviewLoading(true);
    setSessionPreviewLoadKind(loadKind);
    setSessionPreviewError(null);
    if (reveal) {
      setSessionRevealing(true);
    } else if (!options.preserveCurrent) {
      setSessionPreview(null);
    }
    try {
      const result = await api.sessionPreview(session.path, reveal, {
        maxBytes: options.maxBytes,
        loadFull: options.loadFull
      });
      if (requestSeq !== sessionPreviewSeq.current) return;
      const displayName = result.revealed ? session.displayName : enrichedSessionDisplayName(session.displayName, result.text);
      if (displayName !== session.displayName) {
        setPreviewSession((current) => current?.path === session.path ? { ...current, displayName } : current);
        setSessionTitleOverrides((current) => current[session.path] === displayName
          ? current
          : { ...current, [session.path]: displayName });
      }
      setSessionPreview(result);
      if (primaryViewRef.current === "project") {
        const message = loadKind === "more"
          ? `Loaded more of ${displayName}.`
          : loadKind === "full"
            ? `Loaded the whole conversation ${displayName}.`
            : reveal
              ? `Showing the hidden secrets in ${displayName}, on this screen only.`
              : `Opened the conversation ${displayName}.`;
        setStatusText(message);
      }
    } catch (error) {
      if (requestSeq !== sessionPreviewSeq.current) return;
      setSessionPreviewError(error instanceof Error ? error.message : String(error));
    } finally {
      if (requestSeq === sessionPreviewSeq.current) {
        setSessionPreviewLoading(false);
        setSessionPreviewLoadKind(null);
        setSessionRevealing(false);
      }
    }
  }, []);

  const changePreviewVisibility = useCallback((allowReveal: boolean, autoShow: boolean) => {
    if (allowReveal === zoneAllowSensitiveReveal && autoShow === zoneRelaxNonStrongPreview) return;
    previewCacheRef.current.clear();
    // Invalidate responses from the previous policy, including background cache fills.
    selectionSeq.current += 1;
    if ((zoneAllowSensitiveReveal && !allowReveal) || (zoneRelaxNonStrongPreview && !autoShow)) {
      setPreview((current) => hideRevealedPreview(current, allowReveal));
    }
    if (!allowReveal && previewSession) {
      // The masked read immediately clears any old text, even if the IPC read later fails.
      void loadSessionPreviewContent(previewSession, false, { maxBytes: sessionPreview?.previewLimitBytes });
    }
    setZoneAllowSensitiveReveal(allowReveal);
    setZoneRelaxNonStrongPreview(autoShow);
  }, [zoneAllowSensitiveReveal, zoneRelaxNonStrongPreview, previewSession, sessionPreview, loadSessionPreviewContent]);

  const openSession = useCallback((session: SessionDiscoveryCandidate) => {
    if (primaryView === "project" && previewSession?.path === session.path) return;
    invalidateShellOpenIntent();
    pushWorkspaceRoute({}, { recordCurrent: true });
    setProjectSidebarFocus(true);
    setPreviewSession(session);
    setPrimaryView("project");
    setRightPaneView("inspector");
    setStatusText(`Opening ${session.displayName}…`);
  }, [invalidateShellOpenIntent, previewSession, primaryView, pushWorkspaceRoute]);

  // A deep-search result: a conversation opens in the conversation view, a file Code Hangar
  // lists opens in the reader, and anything else (a database, a file inside node_modules)
  // is shown in File Explorer.
  const openDeepSearchHit = useCallback((hit: DocumentHit) => {
    if (hit.kind === "conversation" && hit.sessionPath) {
      // The search reads every conversation; the sidebar may list fewer (conversations
      // without a project and agent chats are optional there). A found one still opens in
      // the reader, read-only with secrets hidden, never as a raw file in File Explorer.
      const session = sessionInventory.find((candidate) => candidate.path === hit.sessionPath) ?? sessionFromSearchHit(hit);
      if (session) {
        // It opens loaded up to the words, on the message that holds them, with the
        // conversation's own search open on the same words.
        const find = { path: session.path, words: documentQuery, matchBytes: hit.matchBytes ?? null };
        sessionFindRef.current = find;
        setSessionFind(find);
        openSession(session);
        return;
      }
    }
    if (hit.nodeId > 0) {
      openDocumentHit(hit.nodeId, hit.projectId);
      return;
    }
    if (hit.deepJobId && hit.deepHitId != null) {
      void api.deepSearchReveal(hit.deepJobId, hit.deepHitId).catch((error: unknown) => setStatusText(backendErrorLine(error, "show it in File Explorer")));
    }
  }, [documentQuery, openDocumentHit, openSession, sessionInventory]);
  useRunningTask(deepSearching ? {
    id: "deep-search",
    label: documentSearchLevel === "everything" ? "Searching inside everything" : "Searching AI conversations",
    stop: { label: "Stop", help: "Stops the search. The results found so far stay.", run: () => { if (deepSearchJob.current) void api.deepSearchCancel(deepSearchJob.current); } }
  } : null);

  // AI Connector: what AI apps are having Code Hangar do now (running tasks), and what they
  // asked it to show the person. The window shows it and says which app asked.
  const [aiAppActions, setAiAppActions] = useState<AiAppActionRunning[]>([]);
  const showAiAppRef = useRef<(show: AiAppShow) => void>(() => undefined);
  showAiAppRef.current = (show: AiAppShow) => {
    showMoment({ tone: "info", title: aiAppShowNote(show), durationMs: 9000 });
    if ((show.kind === "project" || show.kind === "what_changed") && show.projectId != null) {
      if (show.kind === "project") selectProject(show.projectId);
      else openProjectRecap(show.projectId);
    } else if ((show.kind === "file" || show.kind === "old_copies") && show.nodeId != null) {
      if (show.kind === "old_copies") requestShowPreviousVersions(show.nodeId);
      void openNodeInTree(show.nodeId, { projectId: show.projectId ?? null, allowProjectSwitch: true });
    } else if (show.kind === "conversation" && show.path) {
      const session = sessionInventory.find((candidate) => candidate.path === show.path);
      if (session) openSession(session);
      else setStatusText("That conversation isn't in your list right now. Open it from the conversation list.");
    } else if (show.kind === "recovery") {
      showRecovery();
    }
  };
  useEffect(() => {
    if (!connectorFrontendBuild || !hasTauriRuntime()) return;
    let disposed = false;
    const releases: Array<() => void> = [];
    const refreshActions = () => {
      void requireConnectorApi().then((connector) => connector.aiAppActionsRunning()).then((list) => {
        if (!disposed) setAiAppActions(list);
      }).catch(() => undefined);
    };
    const takeShows = () => {
      void requireConnectorApi().then((connector) => connector.aiAppShowTake()).then((shows) => {
        if (!disposed) for (const show of shows) showAiAppRef.current(show);
      }).catch(() => undefined);
    };
    // A request waiting for the person's choice brought the window up: check the requests now.
    const requestsWaiting = () => window.dispatchEvent(new Event(AI_REQUESTS_CHANGED_EVENT));
    for (const [name, run] of [["ai-app-actions-changed", refreshActions], ["ai-app-show-available", takeShows], ["ai-requests-waiting", requestsWaiting]] as const) {
      void listen(name, () => run()).then((release) => {
        if (disposed) release();
        else releases.push(release);
      }).catch(() => undefined);
    }
    refreshActions();
    takeShows();
    return () => {
      disposed = true;
      for (const release of releases) release();
    };
  }, []);

  const revealSessionTokens = useCallback(async () => {
    if (!previewSession || !sessionPreview || !previewPolicy.allowSensitiveReveal) return;
    const expectedSeq = sessionPreviewSeq.current;
    const confirmed = await requestConfirm(
      `Show the hidden secrets in ${previewSession.displayName}? They show on this screen only and are never saved or made searchable.`,
      { confirmLabel: "Show secrets" }
    );
    if (!confirmed || expectedSeq !== sessionPreviewSeq.current) return;
    void loadSessionPreviewContent(previewSession, true, {
      maxBytes: sessionPreview.previewLimitBytes,
      loadFull: !sessionPreview.truncated,
      kind: "reveal",
      preserveCurrent: true
    });
  }, [previewSession, sessionPreview, previewPolicy, loadSessionPreviewContent, requestConfirm]);

  const loadMoreSessionPreview = useCallback(() => {
    if (!previewSession || !sessionPreview?.truncated || sessionPreviewLoading) return;
    const maxBytes = nextSessionPreviewLimit(sessionPreview.previewLimitBytes, sessionPreview.sizeBytes);
    void loadSessionPreviewContent(previewSession, sessionPreview.revealed, {
      maxBytes,
      kind: "more",
      preserveCurrent: true
    });
  }, [loadSessionPreviewContent, previewSession, sessionPreview, sessionPreviewLoading]);

  const loadFullSessionPreview = useCallback(() => {
    if (!previewSession || !sessionPreview?.truncated || sessionPreviewLoading) return;
    void loadSessionPreviewContent(previewSession, sessionPreview.revealed, {
      maxBytes: sessionPreview.previewLimitBytes,
      loadFull: true,
      kind: "full",
      preserveCurrent: true
    });
  }, [loadSessionPreviewContent, previewSession, sessionPreview, sessionPreviewLoading]);

  useEffect(() => {
    if (!previewSession) {
      sessionPreviewSeq.current += 1;
      setSessionPreview(null);
      setSessionPreviewError(null);
      setSessionPreviewLoading(false);
      setSessionPreviewLoadKind(null);
      setSessionRevealing(false);
      return;
    }
    const find = sessionFindRef.current;
    // A conversation read from its start loads up to the words. One read from its end
    // (a .jsonl) opens as usual; the effect below then loads back to the words.
    const maxBytes = find?.path === previewSession.path && find.matchBytes != null && sessionPartShown(previewSession.path) === "first"
      ? sessionBytesForMatch(find.matchBytes)
      : undefined;
    sessionFindReloadedRef.current = null;
    void loadSessionPreviewContent(previewSession, false, maxBytes != null ? { kind: "initial", maxBytes } : { kind: "initial" });
  }, [previewSession, loadSessionPreviewContent]);

  // A found .jsonl conversation opens on its newest part, and the words are often far
  // earlier (the opening request). Load back to them once, so it opens where the words are.
  useEffect(() => {
    const find = sessionFindRef.current;
    if (!previewSession || !sessionPreview || sessionPreviewLoading) return;
    if (!find || find.path !== previewSession.path) return;
    const key = `${find.path}|${find.matchBytes ?? ""}`;
    if (sessionFindReloadedRef.current === key) return;
    const reload = sessionReloadForMatch(sessionPreview, sessionPartShown(previewSession.path), find.matchBytes);
    if (reload == null) return;
    sessionFindReloadedRef.current = key;
    void loadSessionPreviewContent(previewSession, sessionPreview.revealed, reload === "full"
      ? { maxBytes: sessionPreview.previewLimitBytes, loadFull: true, kind: "full", preserveCurrent: true }
      : { maxBytes: reload, kind: "more", preserveCurrent: true });
  }, [loadSessionPreviewContent, previewSession, sessionPreview, sessionPreviewLoading]);

  const refreshWatcherStatus = useCallback(async () => {
    if (resettingRef.current) return;
    const next = await api.watcherStatus(
      preview?.projectId ?? selectedProjectId,
      preview && preview.nodeId > 0 ? preview.nodeId : null
    );
    setWatcherStatus(next);
    const currentNode = next.focused?.currentNode ?? null;
    if (
      preview
      && currentNode
      && currentNode.nodeId === preview.nodeId
      && currentNode.state === "changed"
      && (currentNode.isMarkdown || currentNode.isContext)
    ) {
      const refreshKey = `${preview.projectId}:${currentNode.nodeId}:${currentNode.liveMtime ?? ""}:${currentNode.liveSize ?? ""}`;
      if (watcherPreviewRefreshRef.current !== refreshKey) {
        watcherPreviewRefreshRef.current = refreshKey;
        setBackgroundStatus(`Refreshing preview because ${currentNode.displayName} changed on disk.`);
        // refreshOnly: a background poll must never switch views or routes — it
        // would yank the user out of Overview/Discover/Settings mid-read.
        await openNode(currentNode.nodeId, {
          projectId: preview.projectId,
          recordRecent: false,
          replaceHistory: true,
          refreshOnly: true
        });
        setBackgroundStatus(null);
      }
    } else if (currentNode?.state === "clean") {
      watcherPreviewRefreshRef.current = null;
    }
  }, [openNode, preview, selectedProjectId]);

  useEffect(() => {
    if (!inventoryReady) return;
    let cancelled = false;
    let timerId: number | null = null;
    const schedule = (delay: number) => {
      if (cancelled) return;
      if (timerId !== null) window.clearTimeout(timerId);
      timerId = window.setTimeout(run, delay);
    };
    const run = () => {
      if (cancelled) return;
      if (document.hidden) {
        schedule(120_000);
        return;
      }
      void refreshWatcherStatus().catch((error) => {
        if (!cancelled) {
          setStatusText(backendErrorLine(error, "check your project folders for changes"));
        }
      }).finally(() => {
        const focusedWorkspace = primaryView === "project" && selectedProjectId !== null;
        schedule(focusedWorkspace ? watcherStatus?.pollIntervalMs ?? 30_000 : 60_000);
      });
    };
    const onVisibilityChange = () => {
      if (!document.hidden) schedule(250);
    };
    document.addEventListener("visibilitychange", onVisibilityChange);
    schedule(2_000);
    return () => {
      cancelled = true;
      document.removeEventListener("visibilitychange", onVisibilityChange);
      if (timerId !== null) window.clearTimeout(timerId);
    };
  }, [inventoryReady, primaryView, refreshWatcherStatus, selectedProjectId, watcherStatus?.pollIntervalMs]);

  const revealPreview = useCallback(async () => {
    if (!preview) return;
    if (preview.nodeId <= 0) {
      setStatusText("Show contents works once Code Hangar has finished listing this file. Try again in a moment.");
      return;
    }
    const revealSelectionSeq = selectionSeq.current;
    const confirmed = await requestConfirm(
      `Show the contents of ${preview.displayName}? They show on this screen only, aren’t saved or searchable, and are hidden again when you close Code Hangar.`,
      { confirmLabel: "Show contents" }
    );
    if (!confirmed || revealSelectionSeq !== selectionSeq.current) return;
    setRelationships(null);
    setRelationshipsMembership(null);
    setRelationshipsLoading(false);
    setStatusText("Showing the contents…");
    await yieldToUi();
    if (revealSelectionSeq !== selectionSeq.current) return;
    let nextPreview: FilePreview;
    try {
      nextPreview = await api.fileReveal(
        preview.nodeId,
        previewMode === "edit" ? "source" : previewMode,
        previewPolicy,
        preview.projectId
      );
    } catch (error) {
      if (revealSelectionSeq === selectionSeq.current) {
        setRelationshipsLoading(false);
        setStatusText(backendErrorLine(error, "show the contents"));
      }
      return;
    }
    if (revealSelectionSeq !== selectionSeq.current) return;
    if (nextPreview.projectId !== preview.projectId) {
      setStatusText("Couldn’t show the contents: the file no longer belongs to the project that opened it.");
      return;
    }
    setPreview(nextPreview);
    setTabs((current) => {
      const nextTab = {
        nodeId: nextPreview.nodeId,
        projectId: nextPreview.projectId,
        label: nextPreview.displayName,
        path: nextPreview.displayPath || nextPreview.path
      };
      const existingIndex = current.findIndex((tab) => tab.nodeId === nextPreview.nodeId);
      if (existingIndex < 0) return [...current, nextTab].slice(-8);
      const existing = current[existingIndex];
      if (
        existing.projectId === nextTab.projectId
        && existing.label === nextTab.label
        && existing.path === nextTab.path
      ) return current;
      return current.map((tab, index) => index === existingIndex ? nextTab : tab);
    });
    setStatusText(nextPreview.state === "ready" ? `Showing the contents of ${nextPreview.displayName}.` : nextPreview.blockedReason ?? "These contents can’t be shown.");
  }, [preview, previewMode, previewPolicy, requestConfirm]);

  const dismissProvisionalShellDestination = useCallback(() => {
    invalidateShellOpenIntent();
    selectionSeq.current += 1;
    if (shellViewerRef.current?.rootId === -1) {
      shellViewerRef.current = null;
      setShellViewer(null);
    }
    const retiredViewer = shellViewerRetirementRef.current;
    shellViewerRetirementRef.current = null;
    if (retiredViewer) {
      void queueShellViewerDisposal(retiredViewer).catch(() => undefined);
    }
    setProjects((current) => current.filter((project) => (
      project.id !== -1 && project.id !== retiredViewer?.project.id
    )));
    if (retiredViewer) {
      setRoots((current) => current.filter((root) => root.id !== retiredViewer.rootId));
    }
    for (const key of transientShellNodeIdsRef.current.keys()) {
      if (key.startsWith("-1:")) transientShellNodeIdsRef.current.delete(key);
    }
  }, [invalidateShellOpenIntent, queueShellViewerDisposal]);

  const activateAfterTabRemoval = useCallback(
    async (
      nextTabs: OpenTab[],
      replacementIndex: number,
      removedActiveTab: boolean,
      removedProvisionalDestination: boolean
    ) => {
      if (removedProvisionalDestination) dismissProvisionalShellDestination();
      setTabs(nextTabs);
      if (!removedActiveTab) {
        if (removedProvisionalDestination && nextTabs.length === 0) {
          beginProject(null);
          setSelectedProjectId(null);
          showOverview({ preserveShellIntent: true });
        }
        return;
      }
      const replacement = nextTabs[Math.min(Math.max(replacementIndex, 0), nextTabs.length - 1)];
      if (replacement) {
        await openWorkspaceTab(replacement.nodeId, { replaceHistory: true }, replacement);
      } else {
        manualPreviewClearProjectRef.current = selectedProjectId;
        setPreview(null);
        setRelationships(null);
        setRelationshipsMembership(null);
        setRelationshipsLoading(false);
        setFileOrphanLoading(false);
        if (removedProvisionalDestination) {
          beginProject(null);
          setSelectedProjectId(null);
          showOverview({ preserveShellIntent: true });
        }
      }
    },
    [beginProject, dismissProvisionalShellDestination, openWorkspaceTab, selectedProjectId, showOverview]
  );

  const closeTab = useCallback(
    async (nodeId: number) => {
      const index = tabs.findIndex((tab) => tab.nodeId === nodeId);
      if (index === -1) return;
      const nextTabs = tabs.filter((tab) => tab.nodeId !== nodeId);
      await activateAfterTabRemoval(
        nextTabs,
        index,
        preview?.nodeId === nodeId,
        tabs.some((tab) => tab.projectId === -1) && !nextTabs.some((tab) => tab.projectId === -1)
      );
    },
    [activateAfterTabRemoval, preview, tabs]
  );

  const closeOtherTabs = useCallback(
    async (nodeId: number) => {
      const tab = tabs.find((candidate) => candidate.nodeId === nodeId);
      if (!tab) return;
      await activateAfterTabRemoval(
        [tab],
        0,
        preview ? preview.nodeId !== nodeId : false,
        tabs.some((candidate) => candidate.projectId === -1) && tab.projectId !== -1
      );
    },
    [activateAfterTabRemoval, preview, tabs]
  );

  const closeAllTabs = useCallback(() => {
    void activateAfterTabRemoval([], 0, preview !== null, tabs.some((tab) => tab.projectId === -1));
  }, [activateAfterTabRemoval, preview, tabs]);

  const closeTabsToSide = useCallback(
    async (nodeId: number, side: "left" | "right") => {
      const index = tabs.findIndex((tab) => tab.nodeId === nodeId);
      if (index === -1) return;
      const nextTabs = tabs.filter((_, tabIndex) => (side === "left" ? tabIndex >= index : tabIndex <= index));
      const removedActiveTab = preview ? !nextTabs.some((tab) => tab.nodeId === preview.nodeId) : false;
      await activateAfterTabRemoval(
        nextTabs,
        side === "left" ? 0 : index,
        removedActiveTab,
        tabs.some((tab) => tab.projectId === -1) && !nextTabs.some((tab) => tab.projectId === -1)
      );
    },
    [activateAfterTabRemoval, preview, tabs]
  );

  const closeTabsOutsideProject = useCallback(
    async (projectId: number, preferredNodeId: number) => {
      const nextTabs = tabs.filter((tab) => tab.projectId === projectId);
      const preferredIndex = Math.max(nextTabs.findIndex((tab) => tab.nodeId === preferredNodeId), 0);
      const removedActiveTab = preview ? !nextTabs.some((tab) => tab.nodeId === preview.nodeId) : false;
      await activateAfterTabRemoval(
        nextTabs,
        preferredIndex,
        removedActiveTab,
        tabs.some((tab) => tab.projectId === -1) && !nextTabs.some((tab) => tab.projectId === -1)
      );
    },
    [activateAfterTabRemoval, preview, tabs]
  );

  const copyPath = useCallback(async (path: string) => {
    try {
      if (!navigator.clipboard?.writeText) {
        throw new Error("Clipboard unavailable");
      }
      await navigator.clipboard.writeText(path);
      setStatusText("Path copied to clipboard.");
    } catch {
      setStatusText("Couldn't copy the path: the clipboard isn't available here. Try again in a moment.");
    }
  }, []);

  const copyNodePath = useCallback(async (nodeId: number | null | undefined, fallbackPath: string) => {
    if (!nodeId || nodeId <= 0) {
      await copyPath(fallbackPath);
      return;
    }
    try {
      const fullPath = await api.nodeFullPath(nodeId, fallbackPath);
      await copyPath(fullPath);
    } catch (error) {
      setStatusText(backendErrorLine(error, "copy the path"));
    }
  }, [copyPath]);

  const openNodeWithSystem = useCallback(async (nodeId: number | null | undefined) => {
    if (!nodeId || nodeId <= 0) {
      setStatusText("Open with default app works once Code Hangar has scanned this file. Try again in a moment.");
      return;
    }
    try {
      await api.openNodeExternal(nodeId);
      setStatusText("Opening path with Windows.");
    } catch (error) {
      setStatusText(backendErrorLine(error, "open it with Windows"));
    }
  }, []);

  const revealNodeWithSystem = useCallback(async (nodeId: number | null | undefined) => {
    if (!nodeId || nodeId <= 0) {
      setStatusText("Show in File Explorer works once Code Hangar has scanned this file. Try again in a moment.");
      return;
    }
    try {
      await api.revealNodeExternal(nodeId);
      setStatusText("Showing the item in File Explorer.");
    } catch (error) {
      setStatusText(backendErrorLine(error, "show it in File Explorer"));
    }
  }, []);

  const revealProjectWithSystem = useCallback(async (projectId: number) => {
    try {
      await api.revealProjectExternal(projectId);
      setStatusText("Showing the project in File Explorer.");
    } catch (error) {
      setStatusText(backendErrorLine(error, "show the project in File Explorer"));
    }
  }, []);

  const revealSessionWithSystem = useCallback(async (path: string) => {
    try {
      await api.revealSessionExternal(path);
      setStatusText("Showing the conversation record in File Explorer.");
    } catch (error) {
      setStatusText(backendErrorLine(error, "show the conversation in File Explorer"));
    }
  }, []);

  // The tools one project's shortcut opens. Each project keeps its own list, and the tool it
  // used last is offered first; choosing only remembers the choice, so nothing is started here.
  // The small cache lets a project's own right-click menu tell the truth about that project
  // without making it the open one first.
  const fetchCliTools = useCallback(async (projectId: number) => {
    const next = await api.cliShortcutState(projectId);
    if (next) setCliToolCache((current) => ({ ...current, [projectId]: next }));
    return next;
  }, []);

  const loadCliTools = useCallback(async (projectId: number) => {
    try {
      setCliShortcut(await fetchCliTools(projectId));
    } catch (error) {
      setStatusText(backendErrorLine(error, "look for the tools on this PC"));
    }
  }, [fetchCliTools]);

  const openProjectCliWithSystem = useCallback(async (projectId: number, toolId?: string | null) => {
    setCliShortcutBusy(true);
    try {
      const opened = await api.openProjectCli(projectId, toolId ?? null);
      setStatusText(cliShortcutStatus(opened.label));
      // The tool used last is offered first next time, so the page is read again.
      void loadCliTools(projectId);
    } catch (error) {
      setStatusText(backendErrorLine(error, "open a command-line tool in this project's folder"));
    } finally {
      setCliShortcutBusy(false);
    }
  }, [loadCliTools]);

  const cliToolsChanged = useCallback((projectId: number, next: CliShortcutState, line: string) => {
    setCliToolCache((current) => ({ ...current, [projectId]: next }));
    if (projectId === selectedProjectId) setCliShortcut(next);
    if (line) setStatusText(line);
  }, [selectedProjectId]);

  // The shortcut's tools belong to one project, so they are read when the open project changes.
  // Nothing is read at all in a build that has no shortcut (the strict core build). The previous
  // project's tools are dropped first: they must never be shown, or started, for another one.
  useEffect(() => {
    setCliShortcut(null);
    if (!mutationAvailable || selectedProjectId == null) {
      setCliToolsTarget(null);
      return;
    }
    void loadCliTools(selectedProjectId);
  }, [loadCliTools, mutationAvailable, selectedProjectId]);

  useEffect(() => {
    let cancelled = false;
    const startupAbort = new AbortController();
    const finishStartup = () => {
      window.setTimeout(() => {
        if (!cancelled) {
          setStartupProgress((current) => ({ ...current, active: false }));
        }
      }, 450);
    };

    const runStartup = async () => {
      const [startedHidden, backendWindowVisible] = await Promise.all([
        api.residentStartedHidden().catch(() => false),
        api.residentWindowVisible().catch(() => true)
      ]);
      if (cancelled) return;
      if (shouldDeferResidentUi(startedHidden, backendWindowVisible)) {
        setStartupProgress({
          active: false,
          label: "Running quietly in the background",
          detail: "Code Hangar keeps checking your project folders. Open the window whenever you need it.",
          progress: 0
        });
        setBackgroundStatus(null);
        setStatusText("Code Hangar is running in the background.");
        await waitForResidentUiActivation(startupAbort.signal);
        if (cancelled) return;
      }
      setStartupProgress({
        active: true,
        label: "Opening your projects…",
        detail: "You can look around while your list opens.",
        progress: 8
      });
      setBackgroundStatus("Opening your projects…");
      try {
        await afterFirstPaint();
        if (cancelled) return;
        const cachedProjects = await api.projectsCachedSnapshot();
        if (cancelled) return;
        if (cachedProjects.length > 0) {
          if (shellOpenHasPriorityRef.current) {
            // The eager shell-open effect may already have published a
            // DB-independent Viewer while this cache read was in flight. Keep
            // that newer destination instead of replacing it with the older
            // snapshot and briefly clearing the requested document.
            setProjects((current) => {
              const cachedIds = new Set(cachedProjects.map((project) => project.id));
              return [...cachedProjects, ...current.filter((project) => !cachedIds.has(project.id))];
            });
          } else {
            setProjects(cachedProjects);
          }
          setProjectsFromCache(true);
          setStatusText(`Showing ${cachedProjects.length === 1 ? "1 project" : `${cachedProjects.length} projects`} from last time while your list opens.`);
        }
        await yieldToUi();
        if (cancelled) return;
        let backendStatus = await api.startupStatus();
        while (!cancelled && backendStatus.state === "starting") {
          setStartupProgress({
            active: true,
            label: "Opening your projects…",
            detail: startupWaitDetail(backendStatus.message, backendStatus.elapsedMs),
            progress: Math.min(42, 10 + Math.floor(backendStatus.elapsedMs / 220))
          });
          setBackgroundStatus(startupWaitDetail(backendStatus.message, backendStatus.elapsedMs));
          await delay(140);
          if (cancelled) return;
          backendStatus = await api.startupStatus();
        }
        if (cancelled) return;
        if (backendStatus.state === "failed") {
          throw new Error(backendStatus.message);
        }
        setInventoryReady(true);
        setStartupProgress({
          active: true,
          label: "Loading your projects…",
          detail: "Your list is open. Loading projects now.",
          progress: 46
        });
        // Drain Explorer/file-association requests before starting the first
        // expensive catalog enrichment. This is the hard latency boundary: a
        // requested Markdown body wins over provider/session discovery.
        await drainShellOpenRequests();
        if (cancelled) return;
        await yieldToUi();
        if (cancelled) return;
        const loadedProjects = await api.projectsList();
        if (cancelled) return;
        if (shellOpenHasPriorityRef.current) {
          // `projectsList` may have taken its DB snapshot just before the shell
          // path registered a temporary/new root. Preserve that newer target;
          // the scan-completion refresh will reconcile the complete catalog.
          setProjects((current) => {
            const loadedIds = new Set(loadedProjects.map((project) => project.id));
            return [...loadedProjects, ...current.filter((project) => !loadedIds.has(project.id))];
          });
        } else {
          setProjects(loadedProjects);
        }
        setProjectsFromCache(false);
        if (!shellOpenHasPriorityRef.current) {
          setStartupProgress({
            active: true,
            label: "Projects ready",
            detail: "Pick a project to start.",
            progress: 62
          });
        }
        // Count what the sidebar counts: the demo projects are not the person's projects.
        const ownProjectCount = loadedProjects.filter((project) => !isDemoProject(project)).length;
        const projectsReadyText = ownProjectCount === 0
          ? onlyExampleProjects(loadedProjects)
            // While the examples are hidden, "only the example projects so far" would
            // describe a list the person can't see.
            ? shouldShowDemoProjects(loadedProjects, showDemoProjectsRef.current)
              ? onlyExampleProjectsText("get started")
              : EXAMPLES_HIDDEN_NO_PROJECTS_TEXT
            : "No projects yet. Add your projects to get started."
          : ownProjectCount === 1
            ? "1 project ready."
            : `${ownProjectCount} projects ready. Pick one to start.`;
        if (!shellOpenHasPriorityRef.current) {
          setStatusText(projectsReadyText);
        }
        finishStartup();
        // This tutorial revision runs once per installed edition. Empty inventories
        // continue to hand off to Add Projects after the walkthrough.
        const inventoryHasRealProjects = !loadedProjects.every((project) => isDemoProject(project));
        if (!inventoryHasRealProjects) {
          setSessionInventoryState("fresh");
          setSessionInventoryRefreshing(false);
          setSessionInventoryError(null);
        }
        const tutorialSeen = window.localStorage.getItem(tutorialStorageKey) === "1";
        let hydratedFromCache = false;
        if (shellOpenHasPriorityRef.current) {
          // The explicitly opened file already chose the route. Never cover it
          // with first-run or startup-route UI.
        } else if (!tutorialSeen) {
          // The v2 walkthrough is edition-specific and runs once even when an
          // existing encrypted catalog already contains real projects.
          tourReplayOriginRef.current = null;
          setPaneCollapsed((current) => ({ ...current, left: false }));
          setTourMode("first-run");
        } else if (!inventoryHasRealProjects) {
          setAddProjectsVisible(true);
        } else {
          applyWorkspaceRoute(startupWorkspaceRoute(
            startupPreferences,
            storedStartupRouteRef.current,
            loadedProjects.map((project) => project.id)
          ));
        }
        setStartupRouteResolved(true);
        if (inventoryHasRealProjects) {
          // Paint the session grouping + Active/Archived split immediately from
          // the last cached discovery (the background rediscovery below replaces
          // it with fresh data a moment later). Project ids persist across
          // restarts, so the cached session→project links are still valid.
          const cachedReport = await loadCachedDiscoveryReport();
          if (cachedReport && !cancelled) {
            if (!discoveryHasUserRequestRef.current) setProjectDiscoveryReport(cachedReport);
            setSessionInventory(cachedReport.sessions);
            setSessionInventoryState("cached");
            // The list from last time keeps what that search said about it.
            setSessionListMayMiss(sessionInventoryReportState(cachedReport) === "partial");
            setSessionInventoryError(null);
            hydratedFromCache = true;
          }
        }

        await yieldToUi();
        if (cancelled) return;
        setBackgroundStatus("Loading recent files and settings…");

        const sideData = await loadStartupSideData({
          recentItems: api.recentItemsList,
          pinnedItems: api.pinnedItemsList,
          roots: api.rootsList,
          zones: api.zonesList,
          security: api.securityStatus
        });
        if (cancelled) return;
        if (sideData.data.recentItems) setRecentItems(sideData.data.recentItems);
        if (sideData.data.pinnedItems) setPinnedItems(sideData.data.pinnedItems);
        if (sideData.data.roots) setRoots(sideData.data.roots);
        if (sideData.data.zones) setZones(sideData.data.zones);
        if (sideData.data.security) setSecurity(sideData.data.security);

        const sideDataNames: Record<string, string> = {
          recentItems: "recent files",
          pinnedItems: "pinned items",
          roots: "project folders",
          zones: "protected files",
          security: "safety status"
        };
        const sideDataWarning = sideData.failures.length > 0
          ? `Some details couldn't load: ${sideData.failures.map(({ key, message }) => `${sideDataNames[key] ?? key} (${presentBackendMessage(message).reason})`).join(", ")}. Closing and reopening Code Hangar usually fixes this.`
          : null;

        setStartupProgress({
          active: false,
          label: sideDataWarning ? "Projects ready, with a warning" : "Projects ready",
          detail: sideDataWarning
            ?? "Bigger summaries load when you open them.",
          progress: 100
        });
        setBackgroundStatus(null);
        if (!shellOpenHasPriorityRef.current) {
          setStatusText(sideDataWarning ? `${projectsReadyText} ${sideDataWarning}` : projectsReadyText);
        }

        // Refresh the session grouping and Active/Archived split from a fresh
        // discovery on every launch. The cache hydrate above paints these
        // instantly; this rediscovery (registries + session metadata only — the
        // fast "mapped" path, not the heavy inventory walk) replaces the cached
        // view with current data and re-seeds the cache. Backgrounded so it never
        // delays the ready state; skipped when only demo fixtures exist. When no
        // cache was available it doubles as the first-time restore, so it
        // surfaces a status only in that case (otherwise it freshens silently).
        if (inventoryHasRealProjects) {
          window.setTimeout(() => {
            void (async () => {
              setSessionInventoryRefreshing(true);
              if (!hydratedFromCache) {
                setBackgroundStatus("Loading your AI conversations…");
              }
              try {
                // Replay the include-options that produced the current inventory
                // ("Find Sessions" uses loose+agents), not the Deep Scan checkbox
                // defaults — otherwise Hermes/Independent session groups would
                // silently vanish from the sidebar on every restart.
                const include = readInventoryIncludeOptions();
                const restored = await api.projectDiscoveryReport(
                  500,
                  include?.loose ?? deepScanIncludeLoose,
                  include?.agents ?? deepScanIncludeAgents,
                  false,
                  0,
                  true // Restore sessions without the broad known-folder traversal.
                );
                if (cancelled) return;
                if (!discoveryHasUserRequestRef.current) setProjectDiscoveryReport(restored);
                setSessionInventory(restored.sessions);
                setSessionInventoryState(sessionInventoryReportState(restored));
                setSessionInventoryError(null);
                const grouped = restored.sessions.length;
                if (!hydratedFromCache && grouped > 0 && !discoveryHasUserRequestRef.current) {
                  setStatusText(`Found ${grouped === 1 ? "1 AI conversation" : `${grouped} AI conversations`} and grouped ${grouped === 1 ? "it" : "them"} under your projects.`);
                }
              } catch (error) {
                setSessionInventoryState(hydratedFromCache ? "cached" : "unavailable");
                setSessionInventoryError(presentBackendError(error).reason);
                if (!discoveryHasUserRequestRef.current) setStatusText(hydratedFromCache
                  ? `Couldn't refresh your AI conversations: ${presentBackendError(error).reason}. The list from last time is shown.`
                  : backendErrorLine(error, "load your AI conversations"));
              } finally {
                if (!cancelled) setSessionInventoryRefreshing(false);
                if (!cancelled && !hydratedFromCache) setBackgroundStatus(null);
              }
            })();
          }, 1200);
        }
      } catch (error) {
        if (cancelled) return;
        const reason = presentBackendError(error).reason;
        setSessionInventoryState("unavailable");
        setSessionInventoryRefreshing(false);
        setSessionInventoryError(reason);
        setInventoryReady(false);
        setStartupProgress({
          active: false,
          label: "Code Hangar couldn't open your projects",
          detail: backendReasonLine(error),
          progress: 100
        });
        setBackgroundStatus(null);
        setStatusText(`Code Hangar couldn't open your projects: ${reason}. Close and reopen it to try again.`);
        setStartupRouteResolved(true);
      }
    };

    void runStartup();
    return () => {
      cancelled = true;
      startupAbort.abort();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- startup runs once on mount; it intentionally captures the initial deepScanInclude* toggle values and must NOT re-run when they change
  }, []);

  useEffect(() => {
    if (!inventoryReady) return;
    // The same staleness the space view had: a scan that finished while the user
    // was inside a project left these totals behind, and coming back to the
    // Overview would not reload them because a dashboard already existed.
    const footprintStale = dashboardFootprintRevisionRef.current !== footprintRevision;
    if (dashboard && adapters.length > 0 && !footprintStale) return;
    if (primaryView !== "overview" && rightPaneView !== "dashboard") return;
    if (dashboardAutoLoadAttemptedRef.current && !footprintStale) return;
    if (dashboardFailedRevisionRef.current === footprintRevision) return;

    let cancelled = false;
    const timer = window.setTimeout(() => {
      void afterFirstPaint().then(() => {
        if (!cancelled) {
          dashboardAutoLoadAttemptedRef.current = true;
          void loadDashboardData();
        }
      });
    }, 350);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [adapters.length, dashboard, footprintRevision, inventoryReady, loadDashboardData, primaryView, rightPaneView]);

  useEffect(() => {
    if (!inventoryReady || !selectedProjectId || projectView !== "space") return;
    if (dashboardLoading) return;
    // Having a number is not the same as having the current one. The old guard
    // returned whenever any footprint existed, so this page could show a size
    // from before the last scan and still label it "Complete known scan".
    if (selectedFootprint && dashboardFootprintRevisionRef.current === footprintRevision) return;
    if (dashboardFailedRevisionRef.current === footprintRevision) return;
    void loadDashboardData(true);
  }, [dashboardLoading, footprintRevision, inventoryReady, loadDashboardData, projectView, selectedFootprint, selectedProjectId]);

  useEffect(() => {
    if (!selectedProjectId || selectedProjectId <= 0) return;
    if (!inventoryReady) {
      setStatusText("Saved project information is still opening. The selected project will load automatically when ready.");
      return;
    }
    // Load directly. The previous afterFirstPaint() + timer + cancelled dance gated the load behind a
    // requestAnimationFrame that WebView2 pauses whenever the window is occluded/backgrounded, leaving
    // the spinner stuck with no backend call. loadProjectData is async and self-guards stale loads, so
    // running it immediately on selection is both simpler and robust to window-occlusion state.
    void loadProjectData(selectedProjectId as number);
  }, [inventoryReady, loadProjectData, selectedProjectId]);

  useEffect(() => {
    const pending = pendingTreeRevealRef.current;
    if (!pending || projectWorkspace.loadStatus !== "ready" || selectedProjectId !== pending.projectId) return;
    void revealNodeInLoadedTree(pending.projectId, pending.nodeId);
  }, [projectWorkspace.loadStatus, revealNodeInLoadedTree, selectedProjectId]);

  useEffect(() => {
    if (selectedProjectId === null) return;
    if (displayedProjects.some((project) => project.id === selectedProjectId)) {
      return;
    }
    selectionSeq.current += 1;
    beginProject(null);
    setSelectedProjectId(null);
    setPreview(null);
    setFolderExplanation(null);
    setRelationships(null);
    setRelationshipsMembership(null);
    setRelationshipsLoading(false);
    setFileOrphanLoading(false);
    setTabs([]);
    setBackStack([]);
    setForwardStack([]);
  }, [beginProject, displayedProjects, selectedProjectId]);

  useEffect(() => {
    if (projectWorkspace.loadStatus === "error" && projectWorkspace.error) {
      setStatusText(backendErrorLine(projectWorkspace.error, "open this project"));
    }
  }, [projectWorkspace.error, projectWorkspace.loadStatus]);

  useEffect(() => {
    if (!selectedProjectId) return;
    if (projectView !== "context") return;
    if (projectWorkspace.loadStatus !== "ready") return;
    if (preview || folderExplanation) return;
    if (manualPreviewClearProjectRef.current === selectedProjectId) return;
    const initialContext = selectInitialContextFile(contextFiles);
    if (!initialContext) {
      setStatusText("Project opened. Code Hangar hasn't found any project docs in it yet.");
      return;
    }
    void openNode(initialContext.nodeId, {
      ...INITIAL_CONTEXT_OPEN_OPTIONS,
      projectId: initialContext.projectId
    });
  }, [contextFiles, folderExplanation, openNode, preview, projectView, projectWorkspace.loadStatus, selectedProjectId]);

  useEffect(() => {
    if (!preview) return;
    const expectedNodeId = preview.nodeId;
    const expectedProjectId = preview.projectId;
    const expectedSeq = selectionSeq.current;
    // "edit" is a frontend-only view; the backend still serves the file's source for it.
    const backendMode = previewMode === "edit" || previewMode === "values" ? "source" : previewMode;
    const next = preview.nodeId <= 0
      ? refreshUnindexedPreview(
          preview.projectId,
          preview.path,
          async (path) => {
            const direct = await api.openLocalFilePreviewFull(path, backendMode, previewPolicy);
            if (!direct) {
              throw new Error("The provisional local file is no longer available.");
            }
            return direct.preview;
          },
          (projectId, path) => api.openTargetPreview(projectId, path, backendMode, previewPolicy)
        )
      : preview.wasRevealed && previewPolicy.allowSensitiveReveal
        ? api.fileReveal(preview.nodeId, backendMode, previewPolicy, preview.projectId)
        : api.filePreview(preview.nodeId, backendMode, false, previewPolicy, preview.projectId);
    void next
      .then((nextPreview) => {
        if (expectedSeq !== selectionSeq.current) return;
        if (expectedNodeId > 0 && nextPreview.nodeId !== expectedNodeId) return;
        if (nextPreview.projectId !== expectedProjectId) return;
        const resolvedPreview = nextPreview.nodeId <= 0 && expectedNodeId < 0
          ? { ...nextPreview, nodeId: expectedNodeId }
          : nextPreview;
        if (expectedNodeId < 0 && resolvedPreview.nodeId > 0) {
          transientShellNodeIdsRef.current.delete(`${resolvedPreview.projectId}:${normalizeProjectRootPath(resolvedPreview.path)}`);
          setTabs((current) => current.map((tab) => (
            tab.nodeId === expectedNodeId && tab.projectId === expectedProjectId
            ? {
                nodeId: resolvedPreview.nodeId,
                projectId: resolvedPreview.projectId,
                label: resolvedPreview.displayName,
                path: resolvedPreview.path
              }
            : tab
          )));
        }
        setPreview(resolvedPreview);
      })
      .catch((error) => {
        if (expectedSeq !== selectionSeq.current) return;
        setStatusText(backendErrorLine(error, "refresh the preview"));
      });
    // eslint-disable-next-line react-hooks/exhaustive-deps -- intentional: re-runs only when preview mode/policy change, re-fetching whatever preview is current; depending on `preview` would re-fetch on every selection
  }, [previewMode, previewPolicy]);

  // Seed only a complete authorized source. Leaving Edit or switching files
  // leaves unsaved drafts intact; the original baseline survives external edits.
  useEffect(() => {
    if (previewMode !== "edit" || preview?.state !== "ready" || preview.source == null
      || preview.nodeId <= 0 || preview.truncated || preview.wasRevealed || !textEncodingEditable(preview)) return;
    const draftProject = projects.find((project) => project.id === preview.projectId);
    dispatchFileDraft({ type: "open", file: {
      nodeId: preview.nodeId, projectId: preview.projectId,
      displayName: preview.displayName, path: preview.path,
      projectName: draftProject?.name, projectPath: draftProject?.path,
      baseline: preview.source
    } });
  }, [previewMode, preview, activeDraftKey, activeDraft, dispatchFileDraft, projects]);

  useEffect(() => {
    if (unsavedDraftCount + viewerUnkeptCount === 0) return;
    const preventDraftLoss = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", preventDraftLoss);
    return () => window.removeEventListener("beforeunload", preventDraftLoss);
  }, [unsavedDraftCount, viewerUnkeptCount]);

  const invalidatePreviewCache = useCallback((nodeId: number) => {
    for (const key of previewCacheRef.current.keys()) {
      const [, cachedNodeId] = key.split(":", 3);
      if (cachedNodeId === String(nodeId)) previewCacheRef.current.delete(key);
    }
    // Also discard entries created by an older in-process frontend before the
    // cache key gained its project owner.
    for (const mode of ["rendered", "source", "edit", "values"]) {
      previewCacheRef.current.delete(`${nodeId}:${mode}`);
    }
  }, []);

  // After Code Hangar writes a file (Save, Undo, a previous version put back),
  // its row in Files, the folders above it and Details show the size the file
  // has now instead of the size from the last scan. The write already updated
  // Code Hangar's list; this reads those rows again.
  const refreshWrittenFile = useCallback(async (projectId: number, nodeId: number) => {
    try {
      const row = await refreshProjectNodeRows(projectId, nodeId);
      const size = row?.aggregateApparentBytes;
      if (size == null) return;
      setPreview((current) => (current && current.nodeId === nodeId && current.projectId === projectId
        ? { ...current, sizeBytes: size }
        : current));
    } catch {
      // The file is saved either way; reopening it or the next scan shows the size.
    }
  }, [refreshProjectNodeRows]);

  const saveEditedFile = useCallback(async (reviewedAfterHash: string): Promise<boolean> => {
    if (!changesUnlocked) {
      setStatusText("Editing is off for this project. Turn it on, then save the change again. Nothing was saved.");
      return false;
    }
    if (!preview || !activeDraft || !activeDraftKey || editDraft === null) return false;
    const node = preview.nodeId;
    const previousContent = activeDraft.baseline;
    if (editDraft === previousContent) {
      setStatusText("No changes to save.");
      return false;
    }
    setEditSaving(true);
    let finishWrite: (() => void) | undefined;
    try {
      finishWrite = beginFileWrite(`Saving ${preview.displayName}`);
      // The command returns the EXACT prior bytes it read on disk — use those for Undo, not the
      // possibly size-capped preview, so Undo can never truncate the file.
      const previousOnDisk = await api.writeFileContent(node, editDraft, "manual", previousContent, reviewedAfterHash);
      dispatchFileDraft({ type: "applied", key: activeDraftKey, text: editDraft });
      setEditUndo({ nodeId: node, projectId: preview.projectId, previous: previousOnDisk, applied: editDraft });
      // Optimistically update the in-memory baseline so the editor is no longer "dirty"; drop the
      // cached renders so a later Rendered/Source view re-fetches the new bytes.
      setPreview((current) => (current && current.nodeId === node ? { ...current, source: editDraft } : current));
      invalidatePreviewCache(node);
      void refreshWrittenFile(preview.projectId, node);
      setStatusText(`Saved ${preview.displayName}. The previous version is kept, so you can undo.`);
      return true;
    } catch (error) {
      // Some errors arrive after the file on disk was already replaced ("The file
      // was saved, but …"). Then the text is on disk: stop showing it as an unsaved
      // draft. If the file holds something else, the draft stays unsaved (true),
      // and the cached views re-read the file either way.
      const written = savedDespiteError(error);
      if (written === "saved") {
        dispatchFileDraft({ type: "applied", key: activeDraftKey, text: editDraft });
        setPreview((current) => (current && current.nodeId === node ? { ...current, source: editDraft } : current));
      }
      if (written) {
        invalidatePreviewCache(node);
        void refreshWrittenFile(preview.projectId, node);
      }
      setStatusText(backendErrorLine(error, "save"));
      return written !== null;
    } finally {
      finishWrite?.();
      setEditSaving(false);
    }
  }, [changesUnlocked, preview, activeDraft, activeDraftKey, editDraft, dispatchFileDraft, invalidatePreviewCache, refreshWrittenFile]);

  const discardTextDraft = useCallback(async (key: string) => {
    const result = await confirmFileDraftDiscard(key, (draft) => requestConfirm(
      `Discard your unsaved changes to ${draftQuestionName(draft, projects.find((project) => project.id === draft.projectId))}? The file stays as it is.`,
      { confirmLabel: "Discard changes", tone: "danger" }
    ));
    if (result === "changed") setStatusText("Your text changed while the question was open, so it was kept. Check the latest text, then discard it if you still want to.");
    if (result === "discarded") setStatusText("Unsaved changes discarded. The file stays as it was.");
  }, [projects, requestConfirm]);

  // "Apply my changes on top of the file as it is now", offered when Review
  // change found the file changed on disk: the person's edits are made in the
  // text read again now, and the draft is bound to that text, so Review change
  // and Save go on as usual. Nothing is written to disk here. The editor is
  // read-only until the read settles (like a save), so nothing typed is lost.
  // The merge (and its line diff, shared with Viewer) loads on first use, so
  // it stays out of the main chunk; the editor hold starts before the load.
  const applyEditOnTopOfDisk = useCallback(async (): Promise<ApplyOnTopResult> => {
    if (!preview || !activeDraftKey) return (await import("./fileDraftApplyOnDisk")).fileDraftApplyResult({ status: "nothing" }, "this file", "");
    const { nodeId, projectId, displayName } = preview;
    const key = activeDraftKey;
    setEditSaving(true);
    let finishWrite: (() => void) | undefined;
    try {
      finishWrite = beginFileWrite(`Applying your changes to ${displayName}`);
      const { applyFileDraftOnTopOfDisk, fileDraftApplyResult } = await import("./fileDraftApplyOnDisk");
      const outcome = await applyFileDraftOnTopOfDisk(key, async () => {
        const fresh = await api.filePreview(nodeId, "source", false, previewPolicy, projectId);
        return fresh.nodeId === nodeId && fresh.projectId === projectId && fresh.state === "ready" && fresh.source != null
          && !fresh.truncated && !fresh.wasRevealed && textEncodingEditable(fresh) ? fresh.source : null;
      });
      const result = fileDraftApplyResult(outcome, displayName, key);
      if (outcome.status === "applied") {
        // Rendered and Source show the file as it is now, too.
        setPreview((current) => (current && current.nodeId === nodeId && current.projectId === projectId ? { ...current, source: outcome.onDisk } : current));
        invalidatePreviewCache(nodeId);
        setStatusText(result.message);
      }
      return result;
    } catch (error) {
      return { applied: false, message: backendErrorLine(error, "read the file again") };
    } finally {
      finishWrite?.();
      setEditSaving(false);
    }
  }, [activeDraftKey, invalidatePreviewCache, preview, previewPolicy]);

  const revertEditedFile = useCallback(() => {
    if (activeDraftKey) void discardTextDraft(activeDraftKey);
  }, [activeDraftKey, discardTextDraft]);

  const undoEditedFile = useCallback(async () => {
    if (!editUndo) return;
    if (!changesUnlocked) {
      setStatusText("Editing is off for this project. Turn it on to undo the change. Nothing changed.");
      return;
    }
    if (!(await requestConfirm(
      "Undo your last save? Code Hangar puts the file back to the version from before it. If the file changed since, nothing is written.",
      { confirmLabel: "Undo last change", tone: "danger" }
    ))) return;
    const { nodeId, projectId, previous, applied } = editUndo;
    setEditSaving(true);
    let finishWrite: (() => void) | undefined;
    try {
      finishWrite = beginFileWrite("Undoing your last save");
      await api.writeFileContent(nodeId, previous, "restore", applied);
      setEditUndo(null);
      setPreview((current) => (current && current.nodeId === nodeId ? { ...current, source: previous } : current));
      dispatchFileDraft({ type: "restored", key: fileDraftKey(projectId, nodeId), previousApplied: applied, text: previous });
      invalidatePreviewCache(nodeId);
      void refreshWrittenFile(projectId, nodeId);
      setStatusText("Undone. The file is back to the version from before your last save.");
    } catch (error) {
      // As with saving: an error after the write means the earlier version is
      // already on disk, so the editor must show it rather than the undone text.
      const written = savedDespiteError(error);
      if (written === "saved") {
        setEditUndo(null);
        setPreview((current) => (current && current.nodeId === nodeId ? { ...current, source: previous } : current));
        dispatchFileDraft({ type: "restored", key: fileDraftKey(projectId, nodeId), previousApplied: applied, text: previous });
      }
      if (written) {
        invalidatePreviewCache(nodeId);
        void refreshWrittenFile(projectId, nodeId);
      }
      setStatusText(backendErrorLine(error, "undo"));
    } finally {
      finishWrite?.();
      setEditSaving(false);
    }
  }, [changesUnlocked, dispatchFileDraft, editUndo, invalidatePreviewCache, refreshWrittenFile, requestConfirm]);

  const openRewrite = useCallback((target: RewriteTarget, name: string) => {
    if (!changesUnlocked) {
      // Keep the selected text: once editing is on, Suggest a change opens with it.
      // Connector-only words, so the Local bundle never names Suggest a change.
      setStatusText(connectorFrontendBuild ? "Editing is off for this project. Turn it on and Suggest a change opens next." : "");
      requestChangeAccess({ kind: "rewrite", target, fileName: name });
      return;
    }
    setRewriteTarget(target);
    setRewriteFileName(name);
  }, [changesUnlocked, requestChangeAccess]);

  // Run the rewrite. The configured provider model is used (empty override); the dialog supplies
  // the optional instruction + level. Returns the rewritten text — it is NOT written here.
  const runRewrite = useCallback(async (instruction: string, level: string): Promise<AiRewriteProposal> => {
    if (!rewriteTarget) throw new Error(connectorFrontendBuild ? "No text is selected. Select the text again, then press Suggest a change." : "No text is selected.");
    const connectorApi = await requireConnectorApi();
    return connectorApi.aiRewriteText(rewriteTarget.nodeId, rewriteTarget.snippet, instruction, level, "");
  }, [rewriteTarget]);

  const applyRewriteSuggestion = useCallback(async (proposalId: string): Promise<AiSuggestionApplyResult> => {
    if (!rewriteTarget) throw new Error(connectorFrontendBuild ? "No text is selected. Select the text again, then press Suggest a change." : "No text is selected.");
    if (!changesUnlocked) throw new Error(connectorFrontendBuild ? "Editing is off for this project. Turn it on, then review the suggestion again. Nothing was saved." : "Editing is off for this project. Nothing was saved.");
    const projectId = rewriteTarget.projectId;
    const finishWrite = beginFileWrite(`Applying the suggested change to ${rewriteFileName || "a file"}`);
    try {
    const connectorApi = await requireConnectorApi();
    const result = await connectorApi.applyAiSuggestion(proposalId);
    invalidatePreviewCache(result.nodeId);
    setEditUndo(null);
    await openNode(result.nodeId, {
      projectId,
      mode: "source",
      recordRecent: false,
      refreshOnly: true,
      replaceHistory: true,
      allowProjectSwitch: false
    });
    void refreshWrittenFile(projectId, result.nodeId);
    setStatusText(result.message);
    return result;
    } finally { finishWrite(); }
  }, [changesUnlocked, rewriteTarget, rewriteFileName, invalidatePreviewCache, openNode, refreshWrittenFile]);

  const undoRewriteSession = useCallback(async (nodeId: number, sessionId: string, knownProjectId?: number) => {
    if (!changesUnlocked) throw new Error(connectorFrontendBuild ? "Editing is off for this project. Turn it on to undo this AI change. Nothing changed." : "Editing is off for this project. Nothing changed.");
    // A cancelled confirmation is not an error: nothing changed, so the caller shows nothing.
    // Only the AI Connector edition passes this handler on, so the Local bundle keeps neutral text.
    if (!(await requestConfirm(
      connectorFrontendBuild
        ? "Undo this AI change? Code Hangar puts the file back to the version from before the AI's first edit. It checks the file before changing anything."
        : "Undo this change? Code Hangar checks the file before changing anything.",
      { confirmLabel: connectorFrontendBuild ? "Undo AI change" : "Undo change", tone: "danger" }
    ))) return null;
    const projectId = knownProjectId
      ?? (preview?.nodeId === nodeId ? preview.projectId : selectedProjectId);
    if (!projectId) throw new Error("This file's project is no longer open, so nothing was undone.");
    const finishWrite = beginFileWrite(`Undoing an AI change to ${preview?.nodeId === nodeId ? preview.displayName : "a file"}`);
    try {
    const connectorApi = await requireConnectorApi();
    const result = await connectorApi.undoAiEditSession(nodeId, sessionId);
    invalidatePreviewCache(result.nodeId);
    await openNode(result.nodeId, {
      projectId,
      mode: "source",
      recordRecent: false,
      refreshOnly: true,
      replaceHistory: true,
      allowProjectSwitch: false
    });
    void refreshWrittenFile(projectId, result.nodeId);
    setStatusText(result.message);
    return result;
    } finally { finishWrite(); }
  }, [changesUnlocked, invalidatePreviewCache, openNode, preview, refreshWrittenFile, requestConfirm, selectedProjectId]);

  // Opening unsaved changes from the list continues straight into editing: when
  // editing is off for that project, turning it on comes first, then the file opens.
  const openDraftForEditing = useCallback((draft: { projectId: number; nodeId: number; displayName: string }, mode: "edit" | "values") => {
    setDraftsVisible(false);
    const continueOpening = () => {
      const project = projects.find((candidate) => candidate.id === draft.projectId);
      if ((changesUnlocked && draft.projectId === selectedProjectId) || shellViewer || !project) {
        void openNodeInTree(draft.nodeId, { projectId: draft.projectId, mode });
        return;
      }
      setChangeUnlockNext({ kind: "draft", projectId: draft.projectId, nodeId: draft.nodeId, mode, displayName: draft.displayName });
      setChangeUnlockTarget(project);
    };
    // Viewer covers the workspace, so a project change opens only after Viewer
    // closes; it asks first when Viewer has unsaved changes of its own.
    if (standaloneRef.current) {
      void closeStandaloneViewer({ blockedMessage: VIEWER_DRAFTS_BLOCK_PROJECT_DRAFT, closedMessage: null })
        .then((closed) => { if (closed) continueOpening(); });
      return;
    }
    continueOpening();
  }, [changesUnlocked, closeStandaloneViewer, openNodeInTree, projects, selectedProjectId, shellViewer]);

  useEffect(() => {
    if (projectView !== "connections" || !preview || preview.nodeId <= 0) return;
    const membership = fileMembershipKey(preview.projectId, preview.nodeId);
    if (relationshipsLoading || relationshipsMembership === membership) return;
    loadRelationshipsInBackground(preview.projectId, preview.nodeId, selectionSeq.current, preview.displayName);
  }, [loadRelationshipsInBackground, preview, projectView, relationshipsLoading, relationshipsMembership]);

  useEffect(() => {
    if (projectView !== "connections" || !selectedProjectId) {
      graphMapExpansionPauseRef.current = true;
      graphMapExpansionRunRef.current += 1;
      return;
    }
    let cancelled = false;
    graphMapExpansionPauseRef.current = false;
    graphMapExpansionRunRef.current += 1;
    setGraphMap(null);
    graphMapRef.current = null;
    setGraphMapError(null);
    setGraphMapLoading(true);
    setGraphMapExpansion({ status: "idle", loadedItems: 0, totalItems: 0, message: null });
    void api.projectGraphMap(selectedProjectId, INITIAL_GRAPH_MAP_LIMIT)
      .then((nextMap) => {
        if (!cancelled) {
          graphMapRef.current = nextMap;
          setGraphMap(nextMap);
          setGraphMapExpansion({ status: "idle", ...graphMapItemCounts(nextMap), message: null });
        }
      })
      .catch((error) => {
        if (!cancelled) {
          setGraphMapError(`${presentBackendError(error).reason}.`);
        }
      })
      .finally(() => {
        if (!cancelled) setGraphMapLoading(false);
      });
    return () => {
      cancelled = true;
      graphMapExpansionPauseRef.current = true;
      graphMapExpansionRunRef.current += 1;
    };
  }, [graphMapRevision, projectView, selectedProjectId]);

  const runGraphMapExpansion = useCallback(async (askForConfirmation: boolean) => {
    const projectId = selectedProjectId;
    let currentMap = graphMapRef.current;
    if (!projectId || !currentMap || currentMap.projectId !== projectId) return;
    const currentCounts = graphMapItemCounts(currentMap);
    if (currentCounts.loadedItems >= currentCounts.totalItems) {
      setGraphMapExpansion({ status: "complete", ...currentCounts, message: "All file links are loaded." });
      return;
    }
    if (askForConfirmation) {
      const remaining = currentCounts.totalItems - currentCounts.loadedItems;
      const confirmed = await requestConfirm(
        `Load all file links?\n\n${remaining} more item${remaining === 1 ? "" : "s"} will be read from Code Hangar's list, a batch at a time. This can use more CPU and memory for a while, especially when model files are looked at. Your files don't change.`,
        { confirmLabel: "Load all items" }
      );
      if (!confirmed) return;
    }

    const runId = graphMapExpansionRunRef.current + 1;
    graphMapExpansionRunRef.current = runId;
    graphMapExpansionPauseRef.current = false;
    setGraphMapExpansion({ status: "loading", ...currentCounts, message: "Loading the next batch…" });

    try {
      while (currentMap.nodes.length < currentMap.totalNodes) {
        if (graphMapExpansionRunRef.current !== runId) return;
        if (graphMapExpansionPauseRef.current) {
          setGraphMapExpansion({ status: "paused", ...graphMapItemCounts(currentMap), message: "Paused between batches." });
          return;
        }

        const nextLimit = nextGraphMapExpansionLimit(currentMap);
        if (nextLimit === null) break;
        // A batch doesn't look at every project folder again: it keeps the first load's list.
        const batch = await api.projectGraphMap(projectId, nextLimit, false);
        const nextMap: GraphMap = { ...batch, outOfDateScans: mergeBatchOutOfDateScans(currentMap.outOfDateScans, batch) };
        if (graphMapExpansionRunRef.current !== runId) return;
        if (nextMap.nodes.length <= currentMap.nodes.length && nextMap.totalNodes > nextMap.nodes.length) {
          throw new Error("There are too many file links to load them all here. The ones already loaded stay available.");
        }

        currentMap = nextMap;
        graphMapRef.current = nextMap;
        setGraphMap(nextMap);
        const counts = graphMapItemCounts(nextMap);
        setGraphMapExpansion({
          status: graphMapExpansionPauseRef.current ? "pausing" : "loading",
          ...counts,
          message: graphMapExpansionPauseRef.current ? "Finishing this batch, then pausing…" : "Loading the next batch…"
        });
        if (graphMapExpansionPauseRef.current) {
          setGraphMapExpansion({ status: "paused", ...counts, message: "Paused between batches." });
          return;
        }
        await new Promise<void>((resolve) => window.setTimeout(resolve, 50));
      }

      const finalCounts = graphMapItemCounts(currentMap);
      setGraphMapExpansion({ status: "complete", ...finalCounts, message: "All file links are loaded." });
    } catch (error) {
      const counts = graphMapItemCounts(currentMap);
      setGraphMapExpansion({
        status: "error",
        ...counts,
        message: backendErrorLine(error, "load the rest of the links")
      });
    }
  }, [requestConfirm, selectedProjectId]);

  const pauseGraphMapExpansion = useCallback(() => {
    graphMapExpansionPauseRef.current = true;
    setGraphMapExpansion((current) => current.status === "loading"
      ? { ...current, status: "pausing", message: "Finishing this batch, then pausing…" }
      : current);
  }, []);

  useEffect(() => {
    // Start empty and only search once there are a couple of characters. The
    // backend combines terms across file names, paths and owning projects.
    const trimmed = quickQuery.trim();
    if (trimmed.length < 2) {
      setQuickResults([]);
      setQuickSearchStatus("idle");
      return;
    }
    let cancelled = false;
    setQuickResults([]);
    setQuickSearchStatus("loading");
    const timer = window.setTimeout(() => {
      void api.quickOpen(trimmed)
        .then((results) => {
          if (cancelled) return;
          setQuickResults(results);
          setQuickSearchStatus("idle");
        })
        .catch(() => {
          if (cancelled) return;
          setQuickResults([]);
          setQuickSearchStatus("error");
        });
    }, 150);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [quickQuery]);

  const goBack = useCallback(async () => {
    if (shellViewerRef.current) return;
    const request = ++historyNavigationSeq.current;
    const route = viewBackStack.at(-1);
    if (route) {
      const current = currentWorkspaceRoute(true);
      setViewBackStack((stack) => stack.slice(0, -1));
      setViewForwardStack((stack) => [...stack, current]);
      await applyWorkspaceRoute(route, openNodeInTree);
      return;
    }
    const target = backStack.at(-1);
    if (!target) return;
    const expectedSelection = selectionSeq.current + 1;
    const opened = await openNode(target.nodeId, { projectId: target.projectId, replaceHistory: true, historyRequest: request });
    if (!opened || request !== historyNavigationSeq.current || selectionSeq.current !== expectedSelection) return;
    setBackStack((stack) => stack.at(-1) === target ? stack.slice(0, -1) : stack);
    // With no open preview (e.g. after closing all tabs) there is nothing to put on
    // the forward stack — still reopen the last file instead of a dead Back button.
    if (preview) setForwardStack((stack) => appendFileHistoryEntry(stack, preview, target));
  }, [applyWorkspaceRoute, backStack, currentWorkspaceRoute, openNode, openNodeInTree, preview, viewBackStack]);

  const goForward = useCallback(async () => {
    if (shellViewerRef.current) return;
    const request = ++historyNavigationSeq.current;
    const route = viewForwardStack.at(-1);
    if (route) {
      const current = currentWorkspaceRoute(true);
      setViewForwardStack((stack) => stack.slice(0, -1));
      setViewBackStack((stack) => [...stack, current]);
      await applyWorkspaceRoute(route, openNodeInTree);
      return;
    }
    const target = forwardStack.at(-1);
    if (!target) return;
    const expectedSelection = selectionSeq.current + 1;
    const opened = await openNode(target.nodeId, { projectId: target.projectId, replaceHistory: true, historyRequest: request });
    if (!opened || request !== historyNavigationSeq.current || selectionSeq.current !== expectedSelection) return;
    setForwardStack((stack) => stack.at(-1) === target ? stack.slice(0, -1) : stack);
    if (preview) setBackStack((stack) => appendFileHistoryEntry(stack, preview, target));
  }, [applyWorkspaceRoute, currentWorkspaceRoute, forwardStack, openNode, openNodeInTree, preview, viewForwardStack]);

  const openQuickOpen = useCallback((returnFocus?: HTMLElement | null) => {
    const activeElement = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const candidate = returnFocus ?? activeElement;
    quickOpenReturnFocusRef.current = candidate?.closest('[role="dialog"]')
      ? quickOpenButtonRef.current
      : candidate ?? quickOpenButtonRef.current;
    setContextMenu(null);
    setQuickQuery("");
    setQuickResults([]);
    setQuickSearchStatus("idle");
    setQuickOpenVisible(true);
  }, []);

  const openCommandPalette = useCallback((returnFocus?: HTMLElement | null) => {
    const activeElement = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    commandReturnFocusRef.current = returnFocus ?? activeElement ?? commandButtonRef.current;
    setContextMenu(null);
    setCommandVisible(true);
  }, []);

  const paletteShortcutBlocked = paletteShortcutsBlocked({
    quickOpen: quickOpenVisible,
    commands: commandVisible,
    addProjects: addProjectsVisible,
    tour: tourActive,
    deepScan: deepScanOverlayVisible,
    resetAll: resetAllVisible,
    removeProject: removeProjectTarget !== null,
    rewrite: rewriteTarget !== null,
    confirmation: confirmRequest !== null || listRemovalRequest !== null,
    recovery: Boolean(recoveryState?.pending && !recoveryFrozen),
    finalRemove: finalRemoveReview !== null,
    shellOpen: shellOpenChoice !== null
  });

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      const paletteShortcut = globalPaletteShortcut(
        event.key,
        event.ctrlKey || event.metaKey,
        { shift: event.shiftKey, alt: event.altKey }
      );
      const historyShortcut = event.altKey && (event.key === "ArrowLeft" || event.key === "ArrowRight");
      if (!paletteShortcut && !historyShortcut) return;
      // The guide's reading dialog owns these keys; its practice card and
      // minimized button leave them in the workspace. Check at keypress time.
      if (paletteShortcutBlocked || standaloneRef.current || activeApplicationDialog()) {
        event.preventDefault();
        return;
      }
      if (paletteShortcut === "quick-open") {
        event.preventDefault();
        openQuickOpen();
        return;
      }
      if (paletteShortcut === "commands") {
        event.preventDefault();
        openCommandPalette();
        return;
      }
      if (contextMenu || isEditableTarget(event.target)) {
        return;
      }
      event.preventDefault();
      if (event.key === "ArrowLeft") void goBack();
      else void goForward();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [contextMenu, goBack, goForward, openCommandPalette, openQuickOpen, paletteShortcutBlocked]);

  // Safety net: surface any stray rejected invoke (e.g. a floating `void handler()`
  // whose backend call failed) to the status bar instead of dropping it silently.
  useEffect(() => {
    const onRejection = (event: PromiseRejectionEvent) => {
      const reason = event.reason;
      // Backend errors can contain absolute paths or user-entered text. Keep
      // the useful, redacted presentation in the status bar and never mirror
      // the raw object into WebView/host diagnostic logs.
      console.error("Code Hangar caught an unhandled background error; details stay in the local interface.");
      setStatusText(backendErrorLine(reason, "finish a background task"));
    };
    const onError = (_event: ErrorEvent) => {
      console.error("Code Hangar caught an unhandled interface error; raw details were not logged.");
    };
    window.addEventListener("unhandledrejection", onRejection);
    window.addEventListener("error", onError);
    return () => {
      window.removeEventListener("unhandledrejection", onRejection);
      window.removeEventListener("error", onError);
    };
  }, [setStatusText]);

  const updateFilePin = useCallback(async (
    nodeId: number,
    projectId: number,
    label: string,
    currentlyPinned: boolean
  ) => {
    const nextPinned = !currentlyPinned;
    try {
      if (currentlyPinned) await api.unpinItem(nodeId, "file", projectId);
      else await api.pinItem(nodeId, "file", projectId);
    } catch (error) {
      setStatusText(pinFailureMessage(label, nextPinned, error));
      return;
    }

    const successMessage = pinSuccessMessage(label, nextPinned);
    try {
      await refreshSideData();
      setStatusText(successMessage);
    } catch (error) {
      setStatusText(`${successMessage} The sidebar didn't update: ${presentBackendError(error).reason}.`);
    }
  }, [refreshSideData]);

  const updateProjectPin = useCallback(async (project: ProjectSummary) => {
    const nextPinned = !project.pinned;
    try {
      if (project.pinned) await api.unpinItem(project.id, "project");
      else await api.pinItem(project.id, "project");
    } catch (error) {
      setStatusText(pinFailureMessage(project.name, nextPinned, error));
      return;
    }

    const successMessage = pinSuccessMessage(project.name, nextPinned);
    try {
      await Promise.all([loadProjects(), refreshSideData()]);
      setStatusText(successMessage);
    } catch (error) {
      setStatusText(`${successMessage} The project list didn't update: ${presentBackendError(error).reason}.`);
    }
  }, [loadProjects, refreshSideData]);

  const togglePin = useCallback(async () => {
    if (!preview || preview.nodeId <= 0) {
      setStatusText("You can pin this file once Code Hangar has finished listing it.");
      return;
    }
    await updateFilePin(preview.nodeId, preview.projectId, preview.displayName, selectedPinned);
  }, [preview, selectedPinned, updateFilePin]);

  // Auto-register the strong, deliberate candidates from a discovery report —
  // projects an AI app already lists in its registry, or folders a local session
  // has worked in — that aren't already registered and don't overlap a root,
  // then start scanning them. Returns how many were added. Weaker candidates are
  // left in the report for manual review. Shared by the one-click global Deep
  // Scan and the folder-scoped search.
  const autoRegisterStrongCandidates = useCallback(
    async (result: ProjectDiscoveryReport, shouldStop: () => boolean = () => false): Promise<{
      addedCount: number;
      jobId: string | null;
      inventoryMessage: string | null;
      retryRootIds: number[];
      inventoryStartError: string | null;
      refreshedProjects: ProjectSummary[] | null;
      addedPaths: ReadonlySet<string>;
      /** Stop was pressed: projects already added stay whole and added; no scan was started. */
      stopped?: boolean;
    }> => {
      const strong = result.candidates.filter((candidate) =>
        !candidate.alreadyRegistered
        && candidate.overlapKind === "none"
        // Never auto-add technical candidates (ComfyUI custom_nodes, agent skill
        // folders, dependency dirs an AI session happened to run in). They are
        // still listed below for manual review — just not registered for you.
        && candidate.projectKind !== "technical_candidate"
        // Auto-add real projects: a folder an AI app catalogues as a project, or
        // one a local session actually worked in. Bundled tool examples (launcher
        // demos, etc.) are filtered at the discovery source, so this stays
        // session-inclusive — which is what lets a project's sessions group under
        // it instead of showing as independent.
        && candidate.signals.some((signal) =>
          signal.kind === "session_path" || signal.kind === "app_project_registry"
        )
      );
      // Auto-add only the top-most of any nested set: when one strong candidate
      // sits inside another (a test fixture under its parent project, a
      // sub-package under a monorepo root), the parent already covers it, so
      // registering the child would just duplicate inventory.
      const normalizePath = (value: string) =>
        value.replace(/[\\/]+$/, "").replace(/\//g, "\\").toLowerCase();
      const isNestedUnder = (childPath: string, parentPath: string) => {
        const child = normalizePath(childPath);
        const parent = normalizePath(parentPath);
        return child !== parent && child.startsWith(`${parent}\\`);
      };
      const autoAdd = strong.filter((candidate) =>
        !strong.some((other) => other !== candidate && isNestedUnder(candidate.path, other.path))
      );
      if (autoAdd.length === 0) {
        return {
          addedCount: 0,
          jobId: null,
          inventoryMessage: null,
          retryRootIds: [] as number[],
          inventoryStartError: null as string | null,
          refreshedProjects: null,
          addedPaths: new Set<string>()
        };
      }
      const addedRoots: typeof roots = [];
      const addedPaths = new Set<string>();
      let registrationFailures = 0;
      let stopped = false;
      for (const candidate of autoAdd) {
        // Stop takes effect between projects: each one is added whole or not at all.
        if (shouldStop()) {
          stopped = true;
          break;
        }
        try {
          const root = await api.rootsAdd(candidate.path);
          addedRoots.push(root);
          addedPaths.add(candidate.path);
        } catch {
          registrationFailures += 1;
        }
      }
      if (addedRoots.length === 0) {
        return {
          addedCount: 0,
          jobId: null,
          inventoryMessage: registrationFailures > 0 ? "Code Hangar couldn't add any of the projects it found." : null,
          retryRootIds: [] as number[],
          inventoryStartError: null as string | null,
          refreshedProjects: null,
          addedPaths: new Set<string>(),
          stopped: stopped || shouldStop()
        };
      }
      setRoots((current) => {
        const known = new Set(current.map((root) => root.id));
        return [...current, ...addedRoots.filter((root) => !known.has(root.id))];
      });
      setRecentlyAddedCandidatePaths((current) => new Set([...current, ...addedPaths]));
      let loaded: ProjectSummary[] | null = null;
      let navigationWarning: string | null = null;
      const listTicket = projectListOrderRef.current.issue();
      try {
        loaded = await api.projectsListLite();
        if (projectListOrderRef.current.accept(listTicket)) {
          setProjects(loaded);
          setProjectsFromCache(false);
        }
      } catch (error) {
        navigationWarning = `The project list couldn't refresh yet: ${presentBackendError(error).reason}.`;
      }
      setProjectDiscoveryReport((current) => current ? {
        ...current,
        candidates: current.candidates.map((item) => addedPaths.has(item.path) ? {
          ...item,
          alreadyRegistered: true,
          existingProjectId: loaded?.find((project) => project.path === item.path)?.id ?? item.existingProjectId ?? null,
          sourceKinds: Array.from(new Set([...item.sourceKinds, "code_hangar_registered"]))
        } : item)
      } : current);
      let jobId: string | null = null;
      const retryRootIds = addedRoots.map((root) => root.id);
      if (stopped || shouldStop()) {
        // Stopped while adding: what was added stays added, and its scan waits
        // for Scan them now instead of starting behind the person's Stop.
        void refreshSideData();
        return {
          addedCount: addedRoots.length,
          jobId: null,
          inventoryMessage: navigationWarning,
          retryRootIds,
          inventoryStartError: null,
          refreshedProjects: loaded,
          addedPaths,
          stopped: true
        };
      }
      const startAttempt = await attemptDeepScanInventoryStart(retryRootIds, startInventoryForRoots);
      let inventoryStartError: string | null = null;
      let inventoryMessage: string;
      if (startAttempt.kind === "started") {
        jobId = startAttempt.status.jobId;
        inventoryMessage = startAttempt.status.message || "Scanning started.";
      } else {
        inventoryStartError = presentBackendMessage(startAttempt.error).reason;
        inventoryMessage = backendErrorLine(startAttempt.error, "start the scan");
      }
      if (registrationFailures > 0) {
        inventoryMessage += ` ${registrationFailures} project${registrationFailures === 1 ? "" : "s"} couldn't be added.`;
      }
      if (navigationWarning) inventoryMessage += ` ${navigationWarning}`;
      void refreshSideData();
      return {
        addedCount: addedRoots.length,
        jobId,
        inventoryMessage,
        retryRootIds,
        inventoryStartError,
        refreshedProjects: loaded,
        addedPaths
      };
    },
    [refreshSideData, startInventoryForRoots]
  );

  // The one-click Deep Scan: read every local AI app's project registry across
  // Windows and WSL — no folder to pick — and surface a rewarding progress panel
  // while it maps everything. Honours the two opt-in toggles (loose sessions,
  // agents). Strong matches are auto-added; the rest are listed for review.
  const runGlobalDeepScan = useCallback(async () => {
    if (projectDiscoveryLoading || (deepScanProgress && deepScanProgress.phase !== "done")) {
      setAddProjectsVisible(false);
      if (deepScanProgress) setDeepScanOverlayVisible(true);
      setStatusText("Already finding your projects. Showing progress.");
      return;
    }
    discoveryHasUserRequestRef.current = true;
    deepScanStopRef.current = false;
    setFolderSearchResult(null);
    setProjectDiscoveryLoading(true);
    setProjectDiscoveryError(null);
    setStatusText("Saving your WSL choice before the search starts…");
    let sessionsDiscovered = false;
    try {
      const result = await startWslGatedProjectDiscovery("global", async (appliedWslScan) => {
        // Nothing in this callback can run until set + read-back verification
        // succeeds. A preference failure therefore leaves the dialog in place.
        setAddProjectsVisible(false);
        setDeepScanOverlayVisible(true);
        showDiscover("projects");
        setProjectDiscoveryReport(null);
        setSessionInventoryRefreshing(true);
        setSessionInventoryError(null);
        setDeepScanProgress({
          stages: initialDeepScanStages(installedApps, appliedWslScan),
          phase: "scanning",
          outcome: null,
          projectsFound: 0,
          sessionsFound: 0,
          addedCount: 0,
          note: appliedWslScan
            ? "Checking the project lists your AI apps keep on this PC and inside WSL…"
            : "Checking the project lists your AI apps keep on this PC…"
        });
        return api.projectDiscoveryFindAll(500, deepScanIncludeLoose, deepScanIncludeAgents, false, 0);
      });
      if (result === null || deepScanStopRef.current) {
        // Stopped while reading the AI apps' lists: reading only, so nothing was
        // added or changed, and what was read is dropped rather than shown half done.
        // A stop that arrived after the reading ended: what it found is forgotten too.
        void api.projectDiscoveryForgetFound().catch(() => undefined);
        setDeepScanProgress((current) => current ? {
          ...current,
          phase: "done",
          outcome: "stopped",
          stopRequested: false,
          scanJobId: null,
          retryRootIds: [],
          note: DEEP_SCAN_STOPPED_NOTHING_ADDED
        } : current);
        setStatusText(DEEP_SCAN_STOPPED_NOTHING_ADDED);
        return;
      }
      setProjectDiscoveryReport(result);
      // Populate the sidebar's session inventory too, so a Deep Scan surfaces the
      // sessions (grouped under their projects) — not just the project list.
      setSessionInventory(result.sessions);
      setSessionInventoryState(sessionInventoryReportState(result));
      setSessionInventoryError(null);
      sessionsDiscovered = true;
      persistInventoryIncludeOptions(deepScanIncludeLoose, deepScanIncludeAgents);
      setDeepScanProgress((current) => current ? {
        ...current,
        phase: "registering",
        projectsFound: result.totalCandidates,
        sessionsFound: result.totalSessions,
        note: "Adding the projects you clearly worked on…"
      } : current);
      const {
        addedCount,
        jobId,
        inventoryMessage,
        retryRootIds,
        inventoryStartError,
        refreshedProjects,
        addedPaths,
        stopped
      } = await autoRegisterStrongCandidates(result, () => deepScanStopRef.current);
      const summary = discoverySummaryCounts(result, addedPaths);
      if (stopped) {
        // What was found but not added asks Windows again from now on.
        void api.projectDiscoveryForgetFound().catch(() => undefined);
        const note = deepScanStoppedWhileAddingNote(addedCount);
        if (addedCount > 0 && refreshedProjects) {
          const linkedSessions = relinkDiscoveredSessions(result.sessions, refreshedProjects);
          setSessionInventory(linkedSessions);
          setProjectDiscoveryReport((current) => current ? { ...current, sessions: linkedSessions } : current);
        }
        setDeepScanProgress((current) => current ? {
          ...current,
          phase: "done",
          // Projects already added stay added and wait for Scan them now.
          outcome: addedCount > 0 ? "inventory-not-started" : "stopped",
          stopRequested: false,
          addedCount,
          alreadyInCodeHangar: summary.alreadyInCodeHangar,
          toReview: summary.toReview,
          scanJobId: null,
          retryRootIds,
          note
        } : current);
        setStatusText(note);
        return;
      }
      // Stop pressed while the scan was starting: it is stopped as soon as it exists.
      if (jobId && deepScanStopRef.current) void cancelScanRef.current(jobId);
      // The first discovery ran before these projects were registered. The
      // registration flow already refreshed the lightweight project list, so
      // reuse that result to attach project ids instead of repeating every app
      // registry and session-store read while inventory is starting.
      if (addedCount > 0) {
        if (refreshedProjects) {
          const linkedSessions = relinkDiscoveredSessions(result.sessions, refreshedProjects);
          setSessionInventory(linkedSessions);
          setProjectDiscoveryReport((current) => current ? { ...current, sessions: linkedSessions } : current);
        } else {
          // Rare fallback: if the lightweight project refresh failed, keep the
          // previous proven re-read path so session grouping still self-heals.
          void api
            .projectDiscoveryReport(500, deepScanIncludeLoose, deepScanIncludeAgents, false, 0)
            .then((linked) => {
              setProjectDiscoveryReport(linked);
              setSessionInventory(linked.sessions);
            })
            .catch(() => {
              /* keep the pre-registration view if the refresh fails */
            });
        }
      }
      const reviewNote = summary.toReview > 0
        ? ` ${summary.toReview} suggestion${summary.toReview === 1 ? "" : "s"} to review.`
        : "";
      const inventorySummary = jobId
        ? inventoryMessage ?? "Scanning started."
        : addedCount > 0
          ? `The projects were added, but their scan didn't start: ${inventoryStartError ?? "no scan was started"}.`
          : inventoryMessage;
      setStatusText(
        addedCount > 0
          ? `Added ${addedCount} project${addedCount === 1 ? "" : "s"} for you. ${inventorySummary}${reviewNote}`
          : `Found ${result.totalCandidates} project${result.totalCandidates === 1 ? "" : "s"} in total; none added automatically.${inventorySummary ? ` ${inventorySummary}` : ""}${reviewNote}`
      );
      if (jobId) {
        // Carry the overlay straight into the "building inventory"
        // phase. It shows live scan progress and stays until the scan finishes (an
        // effect dismisses it) — or the user hides it to keep working meanwhile.
        setDeepScanProgress((current) => current ? {
          ...current,
          phase: "building",
          outcome: null,
          addedCount,
          alreadyInCodeHangar: summary.alreadyInCodeHangar,
          toReview: summary.toReview,
          scanJobId: jobId,
          retryRootIds,
          note: addedCount === 1
            ? "Scanning 1 project so you can open its files and project docs."
            : `Scanning ${addedCount} projects so you can open their files and project docs.`
        } : current);
      } else {
        setDeepScanProgress((current) => current ? {
          ...current,
          phase: "done",
          outcome: addedCount > 0 ? "inventory-not-started" : "mapped",
          addedCount,
          alreadyInCodeHangar: summary.alreadyInCodeHangar,
          toReview: summary.toReview,
          scanJobId: null,
          retryRootIds,
          note: addedCount > 0
            ? `${addedCount} project${addedCount === 1 ? " was" : "s were"} added, but their scan didn't start: ${inventoryStartError ?? "no scan was started"}.`
            : "Nothing new was added automatically. Projects already in Code Hangar stay as they are."
        } : current);
      }
    } catch (error) {
      const message = presentBackendError(error).reason;
      const failureLine = backendErrorLine(error, "finish finding your projects");
      if (isWslScanPreferenceApplyError(error)) {
        setDeepScanProgress(null);
        setDeepScanOverlayVisible(false);
        setAddProjectsVisible(true);
        setProjectDiscoveryError(message);
        setStatusText(`Find all my projects didn't start because your WSL choice couldn't be saved: ${asSentence(message)} Nothing was searched.`);
        return;
      }
      setDeepScanProgress((current) => current ? {
        ...current,
        phase: "done",
        outcome: "failed",
        scanJobId: null,
        retryRootIds: [],
        note: failureLine
      } : {
        stages: initialDeepScanStages(installedApps, wslConfirmedChoiceRef.current),
        phase: "done",
        outcome: "failed",
        projectsFound: 0,
        sessionsFound: 0,
        addedCount: 0,
        note: failureLine,
        scanJobId: null,
        retryRootIds: []
      });
      setDeepScanOverlayVisible(true);
      setProjectDiscoveryError(message);
      if (!sessionsDiscovered) {
        setSessionInventoryState((current) => current === "fresh" || current === "partial" || current === "cached" ? "cached" : "unavailable");
        setSessionInventoryError(message);
      }
      setStatusText(failureLine);
    } finally {
      setSessionInventoryRefreshing(false);
      setProjectDiscoveryLoading(false);
    }
  }, [autoRegisterStrongCandidates, deepScanIncludeAgents, deepScanIncludeLoose, deepScanProgress, installedApps, projectDiscoveryLoading, showDiscover, startWslGatedProjectDiscovery]);

  const recoverDeepScan = useCallback(async () => {
    if (!deepScanProgress || deepScanProgress.phase !== "done") return;
    const presentation = deepScanTerminalPresentation(deepScanProgress.phase, deepScanProgress.outcome);
    if (!presentation.action) return;
    const retryRootIds = deepScanProgress.outcome === "stopped"
      ? []
      : deepScanProgress.retryRootIds?.length
        ? deepScanProgress.retryRootIds
        : buildScanStatus?.rootIds ?? [];
    deepScanStopRef.current = false;
    if (retryRootIds.length === 0) {
      // A discovery-stage failure has no inventory roots to resume. Retry the
      // same guarded Deep Scan flow instead of inventing a backend resume API.
      setDeepScanProgress(null);
      await runGlobalDeepScan();
      return;
    }
    const continuing = presentation.action === "resume";
    setDeepScanOverlayVisible(true);
    setDeepScanProgress((current) => current ? {
      ...current,
      phase: "building",
      outcome: null,
      scanJobId: null,
      retryRootIds,
      note: continuing
        ? "Resuming the scan…"
        : "Scanning the projects that were already added…"
    } : current);
    const attempt = await attemptDeepScanInventoryStart(retryRootIds, startInventoryForRoots);
    if (attempt.kind === "started") {
      // Stop pressed while the scan was starting: it is stopped as soon as it exists.
      if (deepScanStopRef.current) void cancelScanRef.current(attempt.status.jobId);
      setDeepScanProgress((current) => current ? {
        ...current,
        phase: "building",
        outcome: null,
        scanJobId: attempt.status.jobId,
        retryRootIds,
        note: continuing
          ? "Scan resumed. What was already scanned stays available."
          : "Scan started for the projects that were already added."
      } : current);
      setStatusText(attempt.status.message || (continuing ? "Scan resumed." : "Scan started."));
      return;
    }
    setDeepScanProgress((current) => current ? {
      ...current,
      phase: "done",
      outcome: "inventory-not-started",
      scanJobId: null,
      retryRootIds,
      note: `The projects stay added, but the scan still didn't start: ${attempt.error}`
    } : current);
    setStatusText(`The scan didn't start: ${attempt.error}`);
  }, [buildScanStatus?.rootIds, deepScanProgress, runGlobalDeepScan, startInventoryForRoots]);

  // Find all my projects' Stop, at whatever step it is: the running scan is
  // stopped like any scan; reading the AI apps' lists ends at once (reading
  // only); adding ends after the project being added now; a scan that is
  // starting is stopped as soon as it exists.
  const stopDeepScan = useCallback(async () => {
    const progress = deepScanProgress;
    if (!progress || progress.phase === "done") return;
    if (progress.phase === "building" && progress.scanJobId) {
      await cancelScanRef.current(progress.scanJobId);
      return;
    }
    deepScanStopRef.current = true;
    setDeepScanProgress((current) => current && current.phase !== "done" ? {
      ...current,
      stopRequested: true,
      note: deepScanStoppingNote(current.phase)
    } : current);
    if (progress.phase === "scanning") {
      try {
        await api.projectDiscoveryCancel();
      } catch {
        // The flow still sees the Stop when the reading ends, and drops what was read.
      }
    }
  }, [deepScanProgress]);

  // Folder-scoped search (Add projects › Search a folder or drive): pick a folder
  // or drive and scan it for projects, auto-adding the strong matches. A
  // temporary look passes its own folder instead of opening the picker.
  const chooseDeepDiscoveryRoot = useCallback(async (presetFolder?: string) => {
    let folder: string | null;
    if (presetFolder) {
      folder = presetFolder;
    } else {
      try {
        folder = await api.pickFolder("Choose a folder or drive to search for projects");
      } catch (error) {
        setStatusText(backendErrorLine(error, "open the folder picker"));
        return;
      }
    }
    // Cancelling the picker is the person's choice, not an error: show nothing.
    if (!folder) return;
    discoveryHasUserRequestRef.current = true;
    setProjectDiscoveryLoading(true);
    setProjectDiscoveryError(null);
    setStatusText("Saving your WSL choice before the search starts…");
    try {
      const result = await startWslGatedProjectDiscovery("folder", async () => {
        setAddProjectsVisible(false);
        setProjectDiscoveryReport(null);
        setFolderSearchResult(null);
        showDiscover("projects");
        setStatusText(`Searching ${folder} for projects. Projects you clearly worked on are added for you.`);
        await yieldToUi();
        return api.projectDiscoveryDeepScan(folder, 500, deepScanIncludeLoose, deepScanIncludeAgents, false, 0);
      });
      setProjectDiscoveryReport(result);
      const { addedCount, inventoryMessage, addedPaths } = await autoRegisterStrongCandidates(result);
      if (addedCount > 0) markSessionInventoryNeedsRefresh();
      setFolderSearchResult({ folder, addedCount });
      // A temporary look whose own folder was just added is now a project.
      if (investigation && [...addedPaths].some((path) => normalizeProjectPath(path) === normalizeProjectPath(investigation.path))) {
        setInvestigation(null);
      }
      const summary = discoverySummaryCounts(result, addedPaths);
      const reviewNote = summary.toReview > 0
        ? ` ${summary.toReview} suggestion${summary.toReview === 1 ? "" : "s"} to review below.`
        : "";
      setStatusText(
        addedCount > 0
          ? `Added ${addedCount} project${addedCount === 1 ? "" : "s"} from ${folder} for you. ${inventoryMessage ?? "Scanning started."}${reviewNote}`
          : `Found ${result.totalCandidates} project${result.totalCandidates === 1 ? "" : "s"} in ${folder}; none added automatically.${inventoryMessage ? ` ${inventoryMessage}` : ""}${reviewNote}`
      );
    } catch (error) {
      const message = presentBackendError(error).reason;
      if (isWslScanPreferenceApplyError(error)) {
        setAddProjectsVisible(true);
        setProjectDiscoveryError(message);
        setStatusText(`Search a folder or drive didn't start because your WSL choice couldn't be saved: ${asSentence(message)} Nothing was searched.`);
        return;
      }
      setProjectDiscoveryError(message);
      setStatusText(backendErrorLine(error, `finish searching ${folder}`));
    } finally {
      setProjectDiscoveryLoading(false);
    }
  }, [autoRegisterStrongCandidates, deepScanIncludeAgents, deepScanIncludeLoose, investigation, markSessionInventoryNeedsRefresh, showDiscover, startWslGatedProjectDiscovery]);

  // Reopens the Find all my projects panel while it runs or after it ends
  // (the status-bar scan readout calls this). Returns false when there is none.
  const openDeepScanPanel = useCallback(() => {
    if (!deepScanProgress) return false;
    setAddProjectsVisible(false);
    setDeepScanOverlayVisible(true);
    return true;
  }, [deepScanProgress]);

  const startRootScan = useCallback(
    async (rootId: number) => {
      setFoldersActionError(null);
      if (rootIsScanning(rootId)) {
        const message = "This folder is already being scanned.";
        setFoldersActionError(message);
        setStatusText(message);
        return;
      }
      try {
        const jobId = await api.scanStart([rootId], performanceMode);
        const status = await api.scanStatus(jobId);
        setScanStatus(status);
        setStatusText(status.message);
        await loadProjectsLite();
      } catch (error) {
        const message = backendErrorLine(error, "start the scan");
        setFoldersActionError(message);
        setStatusText(message);
      }
    },
    [loadProjectsLite, performanceMode, rootIsScanning, setFoldersActionError, setScanStatus]
  );

  // File links' "Re-scan them": one job for the project folders whose links may be
  // out of date. Folders already being scanned are left to that scan. When the scan
  // finishes, refreshAfterScanFinish reloads File links with the new links.
  const rescanOutOfDateFolders = useCallback(async (rootIds: number[]) => {
    const toScan = rootIds.filter((rootId) => !rootIsScanning(rootId));
    if (toScan.length === 0) {
      setStatusText(rootIds.length === 1 ? "This folder is already being scanned." : "These folders are already being scanned.");
      return;
    }
    try {
      const jobId = await api.scanStart(toScan, performanceMode);
      const status = await api.scanStatus(jobId);
      setScanStatus(status);
      setStatusText(status.message);
      await loadProjectsLite();
    } catch (error) {
      setStatusText(backendErrorLine(error, "start the scan"));
    }
  }, [loadProjectsLite, performanceMode, rootIsScanning, setScanStatus]);

  const [compactBusy, setCompactBusy] = useState(false);

  // Re-scan every enabled root in one job (scan_start with no ids → all roots), applying the
  // current scan rules so build/dependency folders indexed by an older version are dropped.
  const rescanAllRoots = useCallback(async () => {
    setFoldersActionError(null);
    if (roots.some((root) => rootIsScanning(root.id))) {
      const message = "A scan is running. Wait for it to finish, then re-scan all folders.";
      setFoldersActionError(message);
      setStatusText(message);
      return;
    }
    try {
      setStatusText("Re-scanning all active project folders…");
      const jobId = await api.scanStart(undefined, performanceMode);
      const status = await api.scanStatus(jobId);
      setScanStatus(status);
      setStatusText(status.message);
      await loadProjectsLite();
    } catch (error) {
      const message = backendErrorLine(error, "re-scan all project folders");
      setFoldersActionError(message);
      setStatusText(message);
    }
  }, [loadProjectsLite, performanceMode, rootIsScanning, roots, setFoldersActionError, setScanStatus]);

  // Shrink the data file: it happens at the next start, before the list opens,
  // never in the open app (an in-process VACUUM can hold the window for minutes).
  // The result is told once the list is open again (startup notice data_file_shrunk).
  const compactDatabase = useCallback(async () => {
    setFoldersActionError(null);
    if (roots.some((root) => rootIsScanning(root.id))) {
      const message = "Stop the running scan first, then shrink Code Hangar's data file.";
      setFoldersActionError(message);
      setStatusText(message);
      return;
    }
    const ok = await requestConfirm(
      "Restart Code Hangar to shrink its data file?\n\nCode Hangar shrinks the file before it opens again. It needs free disk space about the size of the data file, and a lot of memory. With many projects this can take several minutes. Nothing is removed, and your project files don't change.",
      { confirmLabel: "Restart and shrink", cancelLabel: "Not now" }
    );
    if (!ok) return;
    setCompactBusy(true);
    let requested = false;
    try {
      await api.compactDatabase();
      requested = true;
      setStatusText("Restarting to shrink Code Hangar's data file…");
      await api.restartApp();
    } catch (error) {
      const message = requested
        ? `Code Hangar couldn't restart by itself (${presentBackendError(error).reason}). It shrinks its data file the next time it starts.`
        : backendErrorLine(error, "shrink Code Hangar's data file");
      setFoldersActionError(message);
      setStatusText(message);
    } finally {
      setCompactBusy(false);
    }
  }, [requestConfirm, roots, rootIsScanning, setFoldersActionError]);

  // Once per launch, a while after the list is open, ask the
  // backend (off this thread, three header numbers) whether a lot of the data file
  // is unused. Code Hangar never shrinks on its own: the card's button saves the
  // same at-next-start request as Settings, and "Not now" is remembered. The
  // browser preview and builds without the command never have a suggestion.
  const [shrinkSuggestion, setShrinkSuggestion] = useState<ShrinkSuggestion | null>(null);
  const [shrinkSuggestionBusy, setShrinkSuggestionBusy] = useState(false);
  const shrinkSuggestionCheckedRef = useRef(false);
  useEffect(() => {
    if (!inventoryReady || shrinkSuggestionCheckedRef.current) return;
    const timer = window.setTimeout(() => {
      shrinkSuggestionCheckedRef.current = true;
      void afterFirstPaint()
        .then(() => api.dataFileShrinkSuggestion())
        .then((suggestion) => setShrinkSuggestion(suggestion ?? null), () => undefined);
    }, SHRINK_SUGGESTION_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [inventoryReady]);
  const shrinkSuggestionButtons = useMemo(() => shrinkSuggestionActions({
    requestShrinkAtNextStart: () => api.compactDatabase(),
    dismiss: () => api.dataFileShrinkSuggestionDismiss(),
    close: () => setShrinkSuggestion(null),
    setBusy: setShrinkSuggestionBusy,
    setStatusText,
    errorLine: backendErrorLine
  }), []);

  // A moment's "Open its files" names one project. Showing whatever project is
  // selected when the button is pressed opened another project's files if the
  // person had moved on, so the button opens that project's Files tab itself.
  const openProjectFilesRef = useRef<(projectId: number) => void>(() => undefined);
  openProjectFilesRef.current = (projectId) => {
    if (selectedProjectId !== projectId) selectProject(projectId);
    showProjectWorkspace("files");
  };

  // Viewer opens a folder from Windows without adding it. "Add to my projects"
  // closes that temporary look and adds the folder the "Add it as a project"
  // choice proposes, through the same add-and-scan path as Find projects.
  const addShellViewerToProjects = useCallback(async (session: ShellViewerSession) => {
    if (!session.ready || shellViewerClosing) return;
    let folder: string;
    try {
      const inspection = await api.inspectOpenTarget(session.inputPath);
      folder = inspection.knownProjectRoot ?? inspection.automaticProjectRoot;
    } catch (error) {
      setStatusText(backendErrorLine(error, "add this folder to your projects", { unchanged: "Nothing was added." }));
      return;
    }
    const closed = await closeShellViewerSession(session, false);
    if (!closed) {
      setStatusText("Couldn't close Viewer cleanly, so nothing was added. Press Exit Viewer, then use Add projects.");
      return;
    }
    const folderName = displayLocalPath(folder).split(/[\\/]/).filter(Boolean).at(-1) ?? displayLocalPath(folder);
    let root: ScanRoot;
    try {
      root = await api.rootsAdd(folder);
    } catch (error) {
      setStatusText(backendErrorLine(error, `add ${displayLocalPath(folder)} to your projects`, { unchanged: "The folder wasn't changed." }));
      return;
    }
    markSessionInventoryNeedsRefresh();
    setRoots((current) => current.some((item) => item.id === root.id) ? current : [...current, root]);
    let scanNote = "Code Hangar is scanning it now. Scanning only reads your files.";
    try {
      await startInventoryForRoots([root.id]);
    } catch (error) {
      scanNote = `Couldn't start the scan yet: ${presentBackendError(error).reason}. Use Re-scan on the project.`;
    }
    let added: ProjectSummary | undefined;
    const listTicket = projectListOrderRef.current.issue();
    try {
      const loaded = await api.projectsListLite();
      if (projectListOrderRef.current.accept(listTicket)) {
        setProjects(loaded);
        setProjectsFromCache(false);
      }
      added = loaded.find((project) => project.scanRootId === root.id)
        ?? loaded.find((project) => normalizeProjectRootPath(project.path) === normalizeProjectRootPath(root.path));
    } catch {
      // The folder is added; the sidebar catches up on the next refresh.
    }
    if (added) selectProject(added.id);
    const addedId = added?.id ?? 0;
    setStatusText(`${folderName} added to your projects. ${scanNote}`);
    showMoment({
      title: `${folderName} added to your projects`,
      detail: scanNote,
      action: added ? { label: "Open its files", run: () => openProjectFilesRef.current(addedId) } : undefined
    });
    void refreshSideData();
  }, [closeShellViewerSession, markSessionInventoryNeedsRefresh, refreshSideData, selectProject, shellViewerClosing, showMoment, startInventoryForRoots]);

  // Viewer's "Add its folder to my projects": the person confirmed the folder in
  // its dialog (nearest project folder, never a broad one). The folder is added
  // and scanned through the same path as Find projects.
  const addViewerFolderToProjects = useCallback(async (folder: string, fromViewer = false) => {
    const origin = shellOpenIntentGenerationRef.current;
    const source = fromViewer ? viewerStateRef.current.session : null;
    const folderName = displayLocalPath(folder).split(/[\\/]/).filter(Boolean).at(-1) ?? displayLocalPath(folder);
    let root: ScanRoot;
    try {
      root = await api.rootsAdd(folder);
    } catch (error) {
      setStatusText(backendErrorLine(error, `add ${displayLocalPath(folder)} to your projects`, { unchanged: "The folder wasn't changed." }));
      return false;
    }
    markSessionInventoryNeedsRefresh();
    setRoots((current) => current.some((item) => item.id === root.id) ? current : [...current, root]);
    let scanNote = "Code Hangar is scanning it now. Scanning only reads your files.";
    try {
      await startInventoryForRoots([root.id]);
    } catch (error) {
      scanNote = `Couldn't start the scan yet: ${presentBackendError(error).reason}. Use Re-scan on the project.`;
    }
    let added: ProjectSummary | undefined;
    const listTicket = projectListOrderRef.current.issue();
    try {
      const loaded = await api.projectsListLite();
      if (projectListOrderRef.current.accept(listTicket)) {
        setProjects(loaded);
        setProjectsFromCache(false);
      }
      added = loaded.find((project) => project.scanRootId === root.id)
        ?? loaded.find((project) => normalizeProjectRootPath(project.path) === normalizeProjectRootPath(root.path));
    } catch {
      // The folder is added; the sidebar catches up on the next refresh.
    }
    // Registration can finish after the user chose another project or started editing.
    if (shellOpenIntentGenerationRef.current === origin) {
      const current = viewerStateRef.current.session;
      const sameViewer = source && current && current.activeKey === source.activeKey && current.activePlaceKey === source.activePlaceKey
        && current.focusSeq === source.focusSeq && current.tabs.length === source.tabs.length && current.drafts === source.drafts;
      if (sameViewer) exitViewer();
      if (added && (sameViewer || (!current && !source))) selectProject(added.id);
    }
    const addedId = added?.id ?? 0;
    setStatusText(`${folderName} added to your projects. ${scanNote}`);
    showMoment({
      title: `${folderName} added to your projects`,
      detail: scanNote,
      action: added ? { label: "Open its files", run: () => openProjectFilesRef.current(addedId) } : undefined
    });
    void refreshSideData();
    return true;
  }, [exitViewer, markSessionInventoryNeedsRefresh, refreshSideData, selectProject, showMoment, startInventoryForRoots, viewerStateRef]);

  // Ctrl+K used to list eight destinations you could already see in the sidebar.
  // The useful half of a palette is the actions that otherwise live inside a
  // pane you have to know about first - "free unused database space" lives three
  // clicks deep in Settings > Advanced, and nothing about the sidebar suggests it
  // exists. Keywords carry the words people actually type: a search for "vacuum"
  // or "shrink" has to find the compaction command.
  const paletteCommands = useMemo<PaletteCommand[]>(() => {
    const close = () => setCommandVisible(false);
    const go = (run: () => void, movesToPage = false) => () => {
      const opener = commandReturnFocusRef.current;
      close();
      run();
      // The command may have replaced the page, leaving focus on the window or
      // returned to a persistent topbar/sidebar opener (such as Commands or Filter
      // projects). For page-navigation commands, move focus to the destination page
      // unless the command already placed focus somewhere new (a dialog or input).
      window.requestAnimationFrame(() => window.requestAnimationFrame(() => {
        if (shouldFocusPageAfterPalette(document.activeElement, document.body, opener, movesToPage)) {
          focusPageContent();
        }
      }));
    };
    const projectCommandState = projectScopedCommandState(selectedProject?.name ?? null);
    return [
      { id: "quick-open", group: "Find", label: "Quick open a project or file", keywords: "jump goto search open", shortcut: "Ctrl+P", hint: "Jump to a project or file by typing part of its name.", run: go(() => openQuickOpen()) },
      { id: "search", group: "Find", label: "Search inside files", keywords: "content text find grep document search local documents", hint: "Search the words inside your project docs, and inside code or AI conversations if you choose. Private and protected files are never read.", run: go(() => showDiscover("search"), true) },
      { id: "duplicates", group: "Find", label: "Duplicate files", keywords: "find copies same identical space", hint: "Find files that look the same across your projects. Nothing is moved or deleted.", run: go(() => showDiscover("duplicates"), true) },
      { id: "lost", group: "Find", label: "Forgotten projects", keywords: "find missing gone broken lost moved vanished untouched", hint: "Projects you've added that look untouched: not opened in Code Hangar, no project docs or no Git.", run: go(() => showDiscover("lost"), true) },
      { id: "viewer-file", group: "Find", label: "Open a file in Viewer…", keywords: "read open markdown text file outside viewer notes", hint: "Read a Markdown or text file that isn't in your projects. Nothing is added to your projects.", run: go(() => void openFileInViewerPicker()) },
      { id: "viewer-folder", group: "Find", label: "Open a folder in Viewer…", keywords: "read open markdown text folder outside viewer browse", hint: "Read the Markdown and text files in a folder without adding it. Nothing is scanned or added to your projects.", run: go(() => void openFolderInViewerPicker()) },
      { id: "assets", group: "Find", label: "Files with no known links", keywords: "find unused leftover stray orphaned assets", hint: "Media, model and data files that nothing in your projects links to. A hint, not a delete list.", run: go(() => showDiscover("assets"), true) },

      { id: "overview", group: "Go to", label: "Projects overview", keywords: "home start dashboard overview", hint: "Your projects at a glance: new AI work, recent file changes and scan status.", run: go(showOverview, true) },
      { id: "project", group: "Go to", label: "Open the current project", keywords: "current open selected project", contextLabel: projectCommandState.contextLabel, disabled: !projectCommandState.enabled, hint: projectCommandState.projectHelp, run: go(() => showProjectWorkspace("context"), true) },
      ...(mutationAvailable ? [{
        id: "open-cli",
        group: "Go to",
        label: cliShortcutPrimaryLabel ? `Open ${cliShortcutPrimaryLabel} in this project's folder` : "Open a command-line tool in this project's folder",
        keywords: "tool command prompt console codex claude opencode omp qwen kimi start here",
        contextLabel: projectCommandState.contextLabel,
        disabled: !projectCommandState.enabled || !cliShortcutPrimaryLabel,
        hint: cliShortcutProjectHelp(selectedProject?.name ?? "this project", cliShortcutPrimaryLabel),
        run: go(() => {
          if (selectedProjectId != null) void openProjectCliWithSystem(selectedProjectId);
        })
      }] : []),
      { id: "discover", group: "Go to", label: "Find projects", keywords: "explore find browse discover sessions conversations deep scan", hint: "Find the projects and AI conversations your AI apps keep on this PC.", run: go(() => showDiscover("projects"), true) },
      { id: "review", group: "Go to", label: "Cleanup check", keywords: "review and clean safe manage plan space", contextLabel: projectCommandState.contextLabel, disabled: !projectCommandState.enabled, hint: projectCommandState.reviewHelp, run: go(showReview, true) },
      { id: "recovery", group: "Go to", label: "Recovery", keywords: "restore undo backup held archive recover delete permanently cleanup", hint: recoveryNavigationHelp(fileActions), run: go(showRecovery, true) },
      { id: "organize", group: "Go to", label: "Storage overview", keywords: "group tidy arrange organize space", hint: "See where your projects and model files take space. Nothing changes here.", run: go(() => showDiscover("organize"), true) },

      { id: "add-projects", group: "Maintain", label: "Add projects", keywords: "new folder import register scan deep scan discover", hint: "Find all my projects, search a folder or drive, or look at a folder without adding it.", run: go(() => setAddProjectsVisible(true)) },
      { id: "rescan", group: "Maintain", label: "Re-scan all projects", keywords: "refresh update reindex inventory folders", hint: "Scan every project folder that isn't paused, to update Code Hangar's list. Your files aren't changed.", run: go(() => void rescanAllRoots()) },
      { id: "compact", group: "Maintain", label: "Shrink Code Hangar's data file", keywords: "vacuum shrink compact reclaim size database free unused", hint: "Frees space inside Code Hangar's own data file after you've removed projects. Code Hangar restarts to do it, and removes nothing.", run: go(() => void compactDatabase()) },
      { id: "folders", group: "Maintain", label: "Project folders", keywords: "roots paths settings add remove scan folders manage", hint: "See the folders you've added, pause or re-scan them, or remove them from Code Hangar.", run: go(() => showSettings("folders"), true) },
      { id: "protection", group: "Maintain", label: "Protected files", keywords: "safety guard block sensitive private protected locations settings", hint: PROTECTED_FILES_SUMMARY, run: go(() => showSettings("protection"), true) },

      { id: "appearance", group: "This window", label: "Appearance & startup", keywords: "theme dark oled text size compact spacious contrast motion density settings", hint: "Text size, density, contrast, theme and motion.", run: go(() => showSettings("appearance"), true) },
      { id: "advanced", group: "This window", label: "System", keywords: "performance cpu resources diagnostics demo advanced settings support file", hint: "Your version, how hard Code Hangar works your PC, and a support file for troubleshooting.", run: go(() => showSettings("advanced"), true) },
      { id: "learning", group: "This window", label: "Help & tutorials", keywords: "tour guide beginner explain learning help tutorial settings", hint: "Step-by-step guides and the welcome tour.", run: go(() => showSettings("learning"), true) }
    ];
  }, [cliShortcutPrimaryLabel, compactDatabase, fileActions, mutationAvailable, openFileInViewerPicker, openFolderInViewerPicker, openProjectCliWithSystem, openQuickOpen, rescanAllRoots, selectedProject, selectedProjectId, showDiscover, showOverview, showProjectWorkspace, showRecovery, showReview, showSettings]);

  const continueSubtreeScan = useCallback(
    async (navId: number) => {
      try {
        const jobId = await api.scanResumeSubtree(navId, performanceMode);
        const status = await api.scanStatus(jobId);
        setScanStatus(status);
        setStatusText(status.message);
      } catch (error) {
        setStatusText(backendErrorLine(error, "continue the scan"));
      }
    },
    [performanceMode, setScanStatus]
  );

  // What the project tabs need to lead to their next step (see projectFlow.ts):
  // Disk space opens File links or starts the whole-project cleanup check, and
  // What changed offers the next project with new AI work.
  const projectFlowActions = useMemo<ProjectFlowActions>(() => {
    // Viewer allows no file changes and looks up no conversations. Like the file
    // menus, its tabs get no way into Review & clean or to other projects' work.
    if (shellViewer) return { openProjectView: showProjectWorkspace };
    return {
      openProjectView: showProjectWorkspace,
      startProjectCleanupCheck: () => {
        if (!selectedProject) return;
        // A check of this whole project that exists or is loading is kept instead
        // of run again; a one-file or one-folder check is replaced. That keeps the
        // check, not a backup: this starts outside Review & clean, and leaving
        // Review & clean already unlinked any backup from the check (the layout
        // effect on mutationReviewScopeKey), so moving needs a new backup. A backup
        // stays linked only while the person stays in Review & clean on the same
        // check (same target and the same check result).
        const alreadyChecked = planTargetNode === null
          && (planLoading || operationPlan?.target.nodeId === selectedProject.id);
        setPlanTargetNode(null);
        showReview();
        if (!alreadyChecked) void buildPreviewPlan(selectedProject.id);
      },
      reviewProjectGroups,
      // Same rule as the Overview's New AI work to review: only a complete, current
      // conversation list can back up "all caught up".
      reviewListComplete: (realProjectCount === 0 || sessionInventoryState === "fresh")
        && !sessionInventoryRefreshing
        && !sessionInventoryError,
      openProjectRecap
    };
  }, [buildPreviewPlan, openProjectRecap, operationPlan, planLoading, planTargetNode, realProjectCount, reviewProjectGroups, selectedProject, sessionInventoryError, sessionInventoryRefreshing, sessionInventoryState, shellViewer, showProjectWorkspace, showReview]);

  const openInvestigationReview = useCallback((report: FolderInvestigation) => {
    if (report.rootNodeId == null) return;
    selectProject(report.rootNodeId);
    setPlanTargetNode({ nodeId: report.rootNodeId, label: report.path, kind: "project" });
    showReview();
    void buildPreviewPlan(report.rootNodeId);
  }, [buildPreviewPlan, selectProject, showReview]);

  // Investigate an arbitrary folder by path: index it as an ad-hoc (unregistered) root,
  // wait for the scan, then show the report and open the same mutation review on it so it
  // can be backed up / moved / deleted like a project — without joining your projects.
  const runInvestigate = useCallback(async (presetPath?: string) => {
    const origin = shellOpenIntentGenerationRef.current;
    let path: string | null;
    if (presetPath) {
      path = presetPath;
    } else {
      try {
        path = await api.pickFolder("Choose a folder to look at");
      } catch (error) {
        setStatusText(backendErrorLine(error, "open the folder picker"));
        return;
      }
    }
    // Cancelling the picker is the person's choice, not an error: show nothing.
    if (!path || shellOpenIntentGenerationRef.current !== origin) return;
    const run = ++investigationRunRef.current;
    setAddProjectsVisible(false);
    setInvestigation(null);
    setInvestigationBusy(true);
    try {
      setStatusText(`Scanning ${path}. Scanning only reads your files.`);
      const handle = await api.investigateFolder(path, performanceMode);
      const status = await waitForShellOpenScan(handle.jobId);
      if (run !== investigationRunRef.current) return;
      if (status.state === "cancelled") {
        setStatusText("The folder scan was stopped. Open the folder again to read it.");
        return;
      }
      if (status.state === "partial" || status.partial) {
        setStatusText("The folder scan is incomplete. Open the folder again to get a full report.");
        return;
      }
      if (status.state !== "completed") throw new Error(status.error || status.message || "The folder scan did not finish.");
      const report = await api.investigationReport(handle.rootId);
      if (run !== investigationRunRef.current) return;
      const registered = report.owners.some((owner) => owner.relation === "same-path");
      if (!registered) setInvestigation(report);
      setStatusText(
        registered ? `${report.path} is already in your projects.` : report.isOrphan
          ? `${report.path} isn't part of any project you added.`
          : `${report.path} is linked to ${report.owners.length} project${report.owners.length === 1 ? "" : "s"} you added.`
      );
      if (report.rootNodeId != null && shellOpenIntentGenerationRef.current === origin) {
        openInvestigationReview(report);
        if (registered) showMoment({ title: "Already in your projects", detail: report.path });
      } else if (registered && report.rootNodeId != null) {
        showMoment({ title: "Project scan finished", detail: report.path,
          action: { label: "Open project review", run: () => openInvestigationReview(report) } });
      }
    } catch (error) {
      if (run === investigationRunRef.current) setStatusText(backendErrorParagraph(error, "look at this folder"));
    } finally {
      if (run === investigationRunRef.current) setInvestigationBusy(false);
    }
  }, [openInvestigationReview, performanceMode, showMoment, waitForShellOpenScan]);

  // A temporary look can be cleaned the same safe way as a project;
  // adding it to the projects keeps it on the list.
  const addInvestigationToProjects = useCallback(async () => {
    if (!investigation) return;
    if (await addViewerFolderToProjects(investigation.path)) {
      setInvestigation((current) => current === investigation ? null : current);
    }
  }, [addViewerFolderToProjects, investigation]);

  const discardCurrentInvestigation = useCallback(async () => {
    if (!investigation) return;
    if (!(await requestConfirm(
      `Close and forget ${investigation.path}? Code Hangar forgets what it read about this folder, and its cleanup check closes. The folder and its files stay where they are.`,
      { confirmLabel: "Close and forget", tone: "primary" }
    ))) {
      return;
    }
    try {
      await api.discardInvestigation(investigation.rootId);
      setInvestigation((current) => current === investigation ? null : current);
      // Reset the plan context the investigate flow established: it pointed selectedProjectId /
      // planTargetNode at the now-deleted ad-hoc node and may hold a verified-backup id from it,
      // so a later Safe Manage action could otherwise resolve a dangling target or reuse a stale
      // backup. Clearing it leaves the review pane in its harmless "choose a project" state.
      if (investigation.rootNodeId != null && selectedProjectIdRef.current === investigation.rootNodeId) {
        setSelectedProjectId(null);
        setPlanTargetNode(null);
        setOperationPlan(null);
        setRiskReport(null);
        setMutationBackupId(null);
      }
      setStatusText("Closed and forgotten. The folder and its files stay where they are.");
    } catch (error) {
      setStatusText(backendErrorLine(error, "close this folder"));
    }
  }, [investigation, requestConfirm]);

  const toggleRoot = useCallback(
    async (root: ScanRoot) => {
      setFoldersActionError(null);
      if (root.enabled && rootIsScanning(root.id)) {
        const message = "Stop the scan first, then pause this folder.";
        setFoldersActionError(message);
        setStatusText(message);
        return;
      }
      const nextEnabled = !root.enabled;
      try {
        await api.rootsSetEnabled(root.id, nextEnabled);
      } catch (error) {
        const message = scanRootToggleFailureMessage(root.path, nextEnabled, error);
        setFoldersActionError(message);
        setStatusText(message);
        return;
      }

      const successMessage = scanRootToggleMessage(root.path, nextEnabled);
      try {
        await refreshSideData();
        setStatusText(successMessage);
      } catch (error) {
        setStatusText(`${successMessage} The sidebar didn't update: ${presentBackendError(error).reason}.`);
      }
    },
    [refreshSideData, rootIsScanning, setFoldersActionError]
  );

  const unregisterRoot = useCallback(
    async (rootId: number, options: { alreadyConfirmed?: boolean; notes?: ListRemovalChoice } = {}) => {
      setFoldersActionError(null);
      if (rootIsScanning(rootId)) {
        const message = "Stop the scan first, then remove this folder from Code Hangar.";
        setFoldersActionError(message);
        setStatusText(message);
        return;
      }
      const root = roots.find((candidate) => candidate.id === rootId) ?? null;
      const affectedProjects = projects.filter((project) => (
        project.scanRootId === rootId || (root && normalizeProjectRootPath(project.path) === normalizeProjectRootPath(root.path))
      ));
      const affectedProjectIds = affectedProjects.map((project) => project.id);
      if (blockCatalogRemovalForDrafts(affectedProjectIds)) return;
      let notes = options.notes;
      if (!options.alreadyConfirmed) {
        // Removing from the list never touches files, so the tone stays calm.
        // The person chooses whether its notes and comments are kept (they come
        // back when the same folder is added again) or deleted. Anything erased
        // for good, review marks included, needs a ticked checkbox naming it.
        const choice = await requestListRemoval(
          unregisterRootConfirmationMessage(root?.path),
          affectedProjects[0]?.id ?? null
        );
        if (!choice) {
          setStatusText("Removal cancelled. Nothing changed.");
          return;
        }
        notes = choice;
        if (rootIsScanning(rootId)) {
          const message = "Stop the scan first, then remove this folder from Code Hangar.";
          setFoldersActionError(message);
          setStatusText(message);
          return;
        }
      }
      await yieldToUi();
      if (blockCatalogRemovalForDrafts(affectedProjectIds)) return;
      const projectBeingRemoved = affectedProjects[0] ?? null;
      const wasSelected = Boolean(projectBeingRemoved && projectBeingRemoved.id === selectedProjectIdRef.current);
      setStatusText(`Removing ${root?.path ?? "this project folder"} from Code Hangar…`);
      setRoots((current) => current.filter((candidate) => candidate.id !== rootId));
      if (projectBeingRemoved) {
        setProjects((current) => current.filter((project) => project.id !== projectBeingRemoved.id));
      }
      if (wasSelected) {
        if (planJobId) void api.operationPlanCancel(planJobId);
        selectionSeq.current += 1;
        beginProject(null);
        manualPreviewClearProjectRef.current = null;
        setFolderExplanation(null);
        setRelationships(null);
        setRelationshipsMembership(null);
        setRelationshipsLoading(false);
        setFileOrphanLoading(false);
        setPlanTargetNode(null);
        setOperationPlan(null);
        setRiskReport(null);
        setPlanJobId(null);
        setPlanJobStatus(null);
        setPlanLoading(false);
        setPreview(null);
        setTabs([]);
        setBackStack([]);
        setForwardStack([]);
        selectedProjectIdRef.current = null;
        setSelectedProjectId(null);
        setPrimaryView("overview");
        setRightPaneView("dashboard");
      }
      let removalSucceeded = false;
      let outcome: string;
      try {
        await api.rootsUnregister(rootId, notes?.keepNotes ?? true);
        removalSucceeded = true;
        outcome = `Removed ${root?.path ?? "the project folder"} from Code Hangar. Your files stay where they are.${listRemovalOutcomeNote(notes)}`;
      } catch (error) {
        outcome = backendErrorLine(error, `remove ${root?.path ?? "the project folder"} from Code Hangar`);
        setFoldersActionError(outcome);
      }
      // Only the unregister command decides whether removal succeeded. Inventory
      // reloads are independent and cannot turn a completed removal into a failure.
      setStatusText(outcome);
      const refreshWarnings = await refreshCompletedMutationViews([
        { label: "Project list", run: async () => {
          const loaded = await api.projectsList();
          setProjects(loaded);
          setProjectsFromCache(false);
          if (wasSelected && selectedProjectIdRef.current === null) {
            const originalProjectStillExists = !removalSucceeded && projectBeingRemoved
              ? loaded.find((project) => project.id === projectBeingRemoved.id)?.id ?? null
              : null;
            const nextProjectId = originalProjectStillExists ?? visibleProjects(loaded, showDemoProjects)[0]?.id ?? null;
            beginProject(nextProjectId);
            setSelectedProjectId(nextProjectId);
          }
        } },
        { label: "Sidebar", run: refreshSideData }
      ]);
      if (refreshWarnings.length > 0) {
        setStatusText(`${outcome} Part of the screen didn't update (${refreshWarnings.join("; ")}). That doesn't change the result above.`);
      }
    },
    [beginProject, blockCatalogRemovalForDrafts, planJobId, projects, refreshSideData, requestListRemoval, rootIsScanning, roots, setFoldersActionError, showDemoProjects]
  );

  const resetAllProjects = useCallback(async (choice: { keepRecovery: boolean }) => {
    setFoldersActionError(null);
    if (blockCatalogRemovalForDrafts(null)) return;
    const keepRecovery = choice.keepRecovery;
    // A backup, move or restore is never stopped halfway for the person, and
    // the backend refuses to start over while one runs.
    if (mutationBusy) {
      const message = "Code Hangar didn't start over because a backup, move or restore is still running. Nothing changed. Wait for it to finish, then start over. The running tasks button at the top of the window shows what is running and stops what is safe to stop.";
      setFoldersActionError(message);
      setStatusText(message);
      return;
    }
    setStatusText(keepRecovery
      ? "Starting over and keeping Recovery… Code Hangar will restart."
      : "Starting over and erasing Recovery too… Code Hangar will restart.");
    // A cleanup check only reads, so it is stopped for the person. Wait until
    // it has really stopped: until then it holds the lock the backend needs,
    // and the backend would refuse. The backend's own check stays the guard.
    if (planJobId) {
      try {
        await api.operationPlanCancel(planJobId);
        for (let attempt = 0; attempt < 50; attempt += 1) {
          const status = await api.operationPlanStatus(planJobId);
          if (status.state !== "running" && status.state !== "cancelling" && status.state !== "queued") break;
          await new Promise<void>((resolve) => { window.setTimeout(resolve, 100); });
        }
      } catch {
        // The check is gone or can't report: the backend decides below.
      }
    }
    // Stand the watcher poll down for the duration so it doesn't contend with
    // the reset; we resume it if the reset is refused.
    resettingRef.current = true;
    let wipeScheduled = false;
    try {
      // The backend saves a request to delete the data file at the next start,
      // then we restart so the wipe runs before any connection opens. That
      // really frees the disk space. Project files on disk are never touched;
      // the example projects return fresh. With keepRecovery the backend
      // carries the Recovery records across the wipe. Nothing on screen
      // changes before the backend accepts: a refusal leaves everything as it
      // was.
      const removed = await api.resetAllProjects({ keepRecovery });
      wipeScheduled = true;
      // Accepted. Bump the selection sequence so any in-flight project/preview
      // load is ignored, then tear the workspace down to a clean Overview, so
      // nothing renders against a project, file, tab or conversation that the
      // restart erases.
      selectionSeq.current += 1;
      beginProject(null);
      previewCacheRef.current.clear();
      manualPreviewClearProjectRef.current = null;
      setSelectedProjectId(null);
      setPreview(null);
      setPreviewSession(null);
      setSessionPreview(null);
      setSessionPreviewError(null);
      setTabs([]);
      setBackStack([]);
      setForwardStack([]);
      setFolderExplanation(null);
      setRelationships(null);
      setProjectDiscoveryReport(null);
      setSessionInventory([]);
      setSessionInventoryState("fresh");
      setSessionInventoryRefreshing(false);
      setSessionInventoryError(null);
      // Drop the cached discovery so a wiped index can't rehydrate stale grouping
      // on the next launch (an empty snapshot clears the DPAPI-protected store).
      void api.cacheDiscoverySnapshot("").catch(() => {
        console.warn("Discovery snapshot clearing was unavailable during index reset; the backend reset result remains authoritative.");
      });
      setPlanTargetNode(null);
      setOperationPlan(null);
      setRiskReport(null);
      setRoots([]);
      setProjects([]);
      setProjectsFromCache(false);
      // The restart erases the list, so the next launch offers the next step.
      rememberStartOverNotice(keepRecovery ? "kept-recovery" : "erased-recovery");
      setStatusText(`Code Hangar forgot ${removed} project${removed === 1 ? "" : "s"}. Restarting now…`);
      await api.restartApp();
    } catch (error) {
      resettingRef.current = false;
      if (wipeScheduled) {
        const message = `Code Hangar couldn't restart by itself (${presentBackendError(error).reason}). Close and reopen it to finish starting over.`;
        setFoldersActionError(message);
        setStatusText(message);
        void loadProjectsLite();
        return;
      }
      // Refused: nothing on screen was cleared. A refusal that is already a
      // whole sentence ("Code Hangar didn't start over because …") keeps its
      // own next step.
      const reason = presentBackendError(error).reason;
      const refusal = /^Code Hangar /.test(reason)
        ? backendReasonLine(error)
        : `Code Hangar didn't start over: ${reason}.`;
      const message = `${refusal} Your projects stay in the list.`;
      setFoldersActionError(message);
      setStatusText(message);
    }
  }, [beginProject, blockCatalogRemovalForDrafts, loadProjectsLite, mutationBusy, planJobId, setFoldersActionError]);

  const cancelScan = useCallback(async (jobId: string) => {
    try {
      await api.scanCancel(jobId);
    } catch (error) {
      setStatusText(backendErrorLine(error, "stop the scan"));
      return;
    }
    try {
      const status = await api.scanStatus(jobId);
      setScanStatus(status);
      setStatusText(status.message);
      if (!scanStatusIsActive(status)) await refreshAfterScanFinish();
    } catch (error) {
      setStatusText(`Stop requested. Couldn't update the scan progress: ${presentBackendError(error).reason}.`);
    }
  }, [refreshAfterScanFinish, setScanStatus]);
  cancelScanRef.current = cancelScan;

  const removeOrphanProject = useCallback(
    async (project: ProjectSummary, options: { alreadyConfirmed?: boolean; notes?: ListRemovalChoice } = {}) => {
      if (blockCatalogRemovalForDrafts([project.id])) return;
      let notes = options.notes;
      if (!options.alreadyConfirmed) {
        // Files stay on disk (calm tone). The person keeps or deletes its notes
        // and comments; anything erased for good needs a ticked checkbox.
        const choice = await requestListRemoval(unregisterProjectConfirmationMessage(project.name), project.id);
        if (!choice) {
          setStatusText("Removal cancelled. Nothing changed.");
          return;
        }
        notes = choice;
      }
      await yieldToUi();
      if (blockCatalogRemovalForDrafts([project.id])) return;
      const wasSelected = project.id === selectedProjectIdRef.current;
      setStatusText(`Removing ${project.name} from Code Hangar…`);
      setProjects((current) => current.filter((candidate) => candidate.id !== project.id));
      if (wasSelected) {
        if (planJobId) void api.operationPlanCancel(planJobId);
        selectionSeq.current += 1;
        beginProject(null);
        manualPreviewClearProjectRef.current = null;
        setFolderExplanation(null);
        setRelationships(null);
        setRelationshipsMembership(null);
        setRelationshipsLoading(false);
        setFileOrphanLoading(false);
        setPlanTargetNode(null);
        setOperationPlan(null);
        setRiskReport(null);
        setPlanJobId(null);
        setPlanJobStatus(null);
        setPlanLoading(false);
        selectedProjectIdRef.current = null;
        setSelectedProjectId(null);
        setPreview(null);
        setTabs([]);
        setBackStack([]);
        setForwardStack([]);
        setPrimaryView("overview");
        setRightPaneView("dashboard");
      }
      let removalSucceeded = false;
      let outcome: string;
      try {
        await api.projectsUnregister(project.id, notes?.keepNotes ?? true);
        removalSucceeded = true;
        outcome = `Removed ${project.name} from Code Hangar. Your files stay where they are.${listRemovalOutcomeNote(notes)}`;
      } catch (error) {
        outcome = backendErrorLine(error, `remove ${project.name} from Code Hangar`);
      }
      setStatusText(outcome);
      const refreshWarnings = await refreshCompletedMutationViews([
        { label: "Project list", run: async () => {
          const loaded = await api.projectsList();
          setProjects(loaded);
          setProjectsFromCache(false);
          if (wasSelected && selectedProjectIdRef.current === null) {
            const originalProjectStillExists = !removalSucceeded
              ? loaded.find((candidate) => candidate.id === project.id)?.id ?? null
              : null;
            const nextProjectId = originalProjectStillExists ?? visibleProjects(loaded, showDemoProjects)[0]?.id ?? null;
            beginProject(nextProjectId);
            setSelectedProjectId(nextProjectId);
          }
        } },
        { label: "Sidebar", run: refreshSideData }
      ]);
      if (refreshWarnings.length > 0) {
        setStatusText(`${outcome} Part of the screen didn't update (${refreshWarnings.join("; ")}). That doesn't change the result above.`);
      }
    },
    [beginProject, blockCatalogRemovalForDrafts, planJobId, refreshSideData, requestListRemoval, showDemoProjects]
  );

  // De-register a project from the AI apps (Antigravity now): each app's registry entry
  // is backed up, then deleted, so the project stops appearing in that app. Callers pass
  // `armUndo`: when the project's folder is NOT also being deleted, we offer the one-click
  // status-bar Undo. When the folder IS being deleted, restoring just the app entry would
  // point the app at a now-missing folder, so we do NOT arm that misleading Undo — recovery
  // goes through Recover (the folder) instead. The registry backup file is still kept.

  // Unified "Remove project": run the chosen removals. AI-app de-registration and the
  // Code Hangar unregister are instant + reversible and run here; deleting the folder
  // from disk routes into the proven Safe Manage backup→remove review (where the user
  // picks a safe backup location), since that step needs a location and the live node.
  const confirmRemoveProject = useCallback(
    async (opts: { fromApps: boolean; fromHangar: boolean; fromDisk: boolean; filesAction?: "move" | "delete"; notes?: ListRemovalChoice }) => {
      const project = removeProjectTarget;
      if (!project) return;
      setRemoveProjectTarget(null);
      // A new remove operation supersedes any deferred unregister left by an abandoned one.
      pendingPostMoveUnregister.current = null;
      setPendingRemovalNotice(null);
      setRemovalResult(null);
      if (opts.fromHangar && blockCatalogRemovalForDrafts([project.id])) return;
      // Resolve the scan root the way the rest of the file does — by id, then by normalized
      // path (a registered/scanned root often yields scanRootId === null, matchable only by
      // path). Without the fallback, root-backed projects get the wrong unregister path.
      const root =
        roots.find((candidate) => candidate.id === project.scanRootId) ??
        roots.find((candidate) => normalizeProjectRootPath(candidate.path) === normalizeProjectRootPath(project.path));
      const execution = projectRemovalExecution(opts);
      if (execution.removeAppsNow) {
        // Only arm the one-click Undo when the folder is NOT also being deleted; otherwise
        // recovery is through Recover (restoring just the app entry would dangle).
        if (!(await removeProjectFromApps(project))) return;
      }
      if (execution.reviewDisk) {
        // The disk flow needs the project node, so do NOT unregister first — defer it to
        // run after the move completes if the user also asked to forget from Code Hangar.
        pendingPostMoveUnregister.current = execution.deferMetadata
          ? { project, rootId: root?.id ?? null, fromApps: opts.fromApps, fromHangar: opts.fromHangar, filesAction: opts.filesAction === "delete" ? "delete" : "move", notes: opts.notes }
          : null;
        setPendingRemovalNotice(pendingPostMoveUnregister.current);
        selectProject(project.id);
        // Same-project selection deliberately reuses its workspace. A removal handoff
        // must nevertheless reset a previous file/directory review to this whole project.
        if (planJobId) void api.operationPlanCancel(planJobId);
        setPlanTargetNode(null);
        setOperationPlan(null);
        setRiskReport(null);
        setPlanJobId(null);
        setPlanJobStatus(null);
        setPlanLoading(false);
        setMutationBackupId(null);
        setLastMutationMove(null);
        setReviewCheckRequest((value) => value + 1);
        showReview();
        if (opts.filesAction === "delete") {
          // "Delete them…": the Delete dialog opens by itself once this check is ready.
          armDeleteAfterCheck(project.id);
          setStatusText(execution.deferMetadata
            ? `Checking all of ${project.name}. Next: choose how to delete its files. It stays in your AI apps and in Code Hangar until all its files are gone and its folder is empty.`
            : `Checking all of ${project.name}. Next: choose how to delete its files.`);
          return;
        }
        disarmDeleteAfterCheck();
        setStatusText(execution.deferMetadata
          ? `Checking all of ${project.name}. Next: back up, then move its files to a recovery folder. It stays in your AI apps and in Code Hangar until the move finishes.`
          : `Checking all of ${project.name}. Next: back up, then move its files to a recovery folder.`);
        return;
      }
      if (execution.removeHangarNow) {
        if (root) await unregisterRoot(root.id, { alreadyConfirmed: true, notes: opts.notes });
        else await removeOrphanProject(project, { alreadyConfirmed: true, notes: opts.notes });
      }
    },
    [blockCatalogRemovalForDrafts, removeProjectTarget, roots, removeProjectFromApps, removeOrphanProject, unregisterRoot, selectProject, showReview, planJobId, armDeleteAfterCheck, disarmDeleteAfterCheck]
  );

  const undoAppRemoval = useCallback(async () => {
    if (!appRemovalUndo) return;
    const { name, id } = appRemovalUndo;
    await restoreAppRemoval(id, name);
  }, [appRemovalUndo, restoreAppRemoval]);

  // Finishes the list removals a "Remove project" asked for after its files
  // moved, when unsaved changes or an app error paused them. The moved files
  // don't change; the same draft guard and the same commands run as above.
  const finishProjectRemoval = useCallback(async () => {
    const current = removalResult;
    if (!current || removalFinishing) return;
    const hangarPending = current.hangar === "waiting" || current.hangar === "failed";
    if (hangarPending && blockCatalogRemovalForDrafts([current.project.id])) {
      setRemovalResult({ ...current, waitingForUnsaved: true });
      return;
    }
    setRemovalFinishing(true);
    try {
      let apps = current.apps;
      if (apps === "waiting" || apps === "failed") {
        apps = (await removeProjectFromApps(current.project, false)) ? "done" : "failed";
      }
      let hangar = current.hangar;
      if (apps !== "failed" && hangarPending) {
        if (blockCatalogRemovalForDrafts([current.project.id])) {
          setRemovalResult({ ...current, apps, waitingForUnsaved: true });
          return;
        }
        try {
          if (current.rootId != null) await api.rootsUnregister(current.rootId, current.notes?.keepNotes ?? true);
          else await api.projectsUnregister(current.project.id, current.notes?.keepNotes ?? true);
          hangar = "done";
          clearRemovedProjectWorkspace(current.project.id);
          setStatusText(current.filesAction === "delete"
            ? `Removed ${current.project.name} from Code Hangar. Its files were deleted.${listRemovalOutcomeNote(current.notes)}`
            : `Removed ${current.project.name} from Code Hangar. Its files are in the recovery folder, and you can restore them from Recovery.${listRemovalOutcomeNote(current.notes)}`);
        } catch (error) {
          hangar = "failed";
          setStatusText(backendErrorLine(error, `remove ${current.project.name} from Code Hangar`));
        }
        await refreshCompletedMutationViews([
          { label: "Sidebar", run: refreshSideData },
          { label: "Project list", run: async () => {
            const loaded = await api.projectsList();
            setProjects(loaded);
            setProjectsFromCache(false);
          } }
        ]);
      }
      setRemovalResult({ ...current, apps, hangar, waitingForUnsaved: false });
    } finally {
      setRemovalFinishing(false);
    }
  }, [blockCatalogRemovalForDrafts, clearRemovedProjectWorkspace, refreshSideData, removalFinishing, removalResult, removeProjectFromApps]);

  // Each finished step of Free up space names the next one. The move action
  // goes through a ref so a late click on the moment always uses the current
  // check and backup, never the ones from when the moment appeared.
  const runMutationMoveRef = useRef(runMutationMove);
  useEffect(() => {
    runMutationMoveRef.current = runMutationMove;
  }, [runMutationMove]);
  const announcedBackupRef = useRef<number | null>(null);
  // The Backup done moment offers to move with that backup. Once the backup is
  // used by a move, or unlinked from the check, that offer is stale: it would only
  // refuse, and it sat right above the move's own Open Recovery moment, so a click
  // meant for Open Recovery could land on it and leave the person in Review & clean.
  const backupMomentIdRef = useRef<number | null>(null);
  useEffect(() => {
    if (mutationBackupId === announcedBackupRef.current) return;
    announcedBackupRef.current = mutationBackupId;
    if (backupMomentIdRef.current !== null) {
      dismissMoment(backupMomentIdRef.current);
      backupMomentIdRef.current = null;
    }
    if (mutationBackupId === null) return;
    backupMomentIdRef.current = showMoment({
      tone: "success",
      title: "Backup done: every copy checked",
      detail: "Next: move the files to a recovery folder. Nothing is deleted.",
      action: {
        label: "Move to recovery folder…",
        run: () => {
          // Leaving Review & clean unlinks the backup from the check, and a
          // refusal there would land out of sight. Go back and say what's needed.
          if (primaryViewRef.current !== "review") {
            showReview();
            setLastMutationStep("move");
            setMutationMessage("You left Review & clean, so that backup is no longer linked to this check. It's still kept on disk. Back up again, then move. Nothing was moved.");
            return;
          }
          // runMutationMove itself refuses while a backup or move is running.
          void runMutationMoveRef.current();
        }
      }
    });
  }, [dismissMoment, mutationBackupId, showMoment, showReview]);
  const announcedMoveRef = useRef<MutationMoveSummary | null>(null);
  // Read at click time, so a late click uses the current navigation, not the one
  // from when the moment appeared.
  const showRecoveryRef = useRef(showRecovery);
  useEffect(() => {
    showRecoveryRef.current = showRecovery;
  }, [showRecovery]);
  useEffect(() => {
    if (!lastMutationMove || announcedMoveRef.current === lastMutationMove) return;
    announcedMoveRef.current = lastMutationMove;
    if (backupMomentIdRef.current !== null) {
      dismissMoment(backupMomentIdRef.current);
      backupMomentIdRef.current = null;
    }
    const outcome = mutationMoveOutcome(lastMutationMove);
    showMoment({
      tone: outcome.stopped ? "info" : "success",
      title: outcome.title,
      detail: outcome.stopped
        ? "Nothing was lost. Files already moved are back in the project, and their copies stay in the recovery folder."
        : "Next: restore them or delete them permanently in Recovery.",
      action: { label: "Open Recovery", run: () => showRecoveryRef.current() }
    });
  }, [dismissMoment, lastMutationMove, showMoment]);

  // Refresh: follow projects moved on the same drive,
  // mark the ones that can't be found (never remove them on its own), then look for
  // new projects with Find all.
  const [projectLocations, setProjectLocations] = useState<Record<number, ProjectLocation>>({});
  const [projectRefreshBusy, setProjectRefreshBusy] = useState(false);
  const rememberLocation = useCallback((location: ProjectLocation) => {
    setProjectLocations((current) => {
      const next = { ...current };
      if (isMarkedLocation(location)) next[location.projectId] = location;
      else delete next[location.projectId];
      return next;
    });
  }, []);
  // Not found and drive-not-connected marks come back when the window opens again (the
  // window is rebuilt from the tray): a read-only check, nothing is followed or removed.
  const startupLocationsChecked = useRef(false);
  useEffect(() => {
    if (startupLocationsChecked.current || shellViewer || projects.length === 0) return;
    startupLocationsChecked.current = true;
    api.projectsLocationCheck()
      .then((locations) => {
        const marked = locations.filter(isMarkedLocation);
        setProjectLocations((current) => (Object.keys(current).length > 0
          ? current
          : Object.fromEntries(marked.map((location) => [location.projectId, location]))));
      })
      .catch(() => undefined);
  }, [projects.length, shellViewer]);
  const followMovedProject = useCallback(async (location: ProjectLocation) => {
    const result = await api.projectFollowMove(location.projectId);
    const project = projects.find((candidate) => candidate.id === location.projectId);
    if (project?.scanRootId != null) void startRootScan(project.scanRootId);
    return result;
  }, [projects, startRootScan]);
  const refreshProjects = useCallback(async () => {
    if (projectRefreshBusy) return;
    setProjectRefreshBusy(true);
    setStatusText("Checking where your projects are…");
    try {
      const locations = await api.projectsLocationCheck();
      const followed: ProjectLocation[] = [];
      const marked: ProjectLocation[] = [];
      let failedToFollow = 0;
      for (const location of locations) {
        if (location.status === "moved" && mutationAvailable) {
          try {
            followed.push(await followMovedProject(location).then(() => location));
            continue;
          } catch {
            failedToFollow += 1;
            marked.push({ ...location, status: "missing" });
            continue;
          }
        }
        if (isMarkedLocation(location)) marked.push(location);
      }
      setProjectLocations(Object.fromEntries(marked.map((location) => [location.projectId, location])));
      if (followed.length > 0) {
        await loadProjects();
        await refreshSideData();
      }
      setStatusText(refreshSummary(followed, marked, failedToFollow));
    } catch (error) {
      setStatusText(backendErrorLine(error, "check where your projects are"));
    } finally {
      setProjectRefreshBusy(false);
    }
    void runGlobalDeepScan();
  }, [followMovedProject, loadProjects, mutationAvailable, projectRefreshBusy, refreshSideData, runGlobalDeepScan]);
  const checkProjectAgain = useCallback(async (project: ProjectSummary) => {
    try {
      let location = await api.projectLocationCheck(project.id);
      if (location.status === "moved" && mutationAvailable) {
        location = await followMovedProject(location);
        await loadProjects();
        await refreshSideData();
        setStatusText(`${project.name} was moved; Code Hangar followed it to ${location.path}. Its notes and comments stayed with it.`);
      } else if (isMarkedLocation(location)) {
        setStatusText(`${project.name}: ${locationPillLabel(location.status).toLowerCase()}. Nothing was removed.`);
      } else {
        setStatusText(`${project.name} is where Code Hangar expects it.`);
      }
      rememberLocation(location);
    } catch (error) {
      setStatusText(backendErrorLine(error, `check ${project.name} again`));
    }
  }, [followMovedProject, loadProjects, mutationAvailable, refreshSideData, rememberLocation]);
  const locateProject = useCallback(async (project: ProjectSummary) => {
    try {
      const nearby = await api.projectLocateSuggestions(project.id);
      const folderName = (path: string) => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop()?.toLowerCase() ?? "";
      const fromApps = (projectDiscoveryReport?.candidates ?? [])
        .filter((candidate) => !candidate.alreadyRegistered && folderName(candidate.path) === folderName(project.path))
        .map((candidate) => candidate.path);
      const found = [...new Set([...nearby, ...fromApps])].slice(0, 3);
      let chosen: string | null = null;
      for (const path of found) {
        const useIt = await requestConfirm(
          `Code Hangar found a folder that may be ${project.name}: ${path}. Use it? Windows asks first, as when you add a folder. Its notes, comments and history stay with it.`,
          { confirmLabel: "Use this folder", cancelLabel: "Not this one" }
        );
        if (useIt) {
          chosen = path;
          break;
        }
      }
      if (!chosen) chosen = await api.pickFolder(`Where is ${project.name} now?`, "moved project");
      if (!chosen) {
        setStatusText("Nothing changed.");
        return;
      }
      const result = await api.projectRelocateTo(project.id, chosen);
      rememberLocation(result);
      await loadProjects();
      await refreshSideData();
      if (project.scanRootId != null) void startRootScan(project.scanRootId);
      setStatusText(`${project.name} is now at ${result.path}. Its notes, comments and history stayed with it, and it's being scanned again.`);
    } catch (error) {
      setStatusText(backendErrorLine(error, `point ${project.name} at that folder`));
    }
  }, [loadProjects, projectDiscoveryReport, refreshSideData, rememberLocation, requestConfirm, startRootScan]);

  const showProjectMenu = useCallback(
    (project: ProjectSummary, event: MouseEvent<HTMLElement>) => {
      event.preventDefault();
      event.currentTarget.focus({ preventScroll: true });
      const root = project.scanRootId != null
        ? roots.find((candidate) => candidate.id === project.scanRootId)
        : roots.find((candidate) => candidate.path === project.path);
      const isScanning = root ? rootIsScanning(root.id) : false;
      const anchor = contextMenuCoordinates(event.clientX, event.clientY, event.currentTarget.getBoundingClientRect());
      setContextMenu({
        x: anchor.x,
        y: anchor.y,
        label: project.name,
        items: [
          ...(isMarkedLocation(projectLocations[project.id]) ? [
            {
              id: "check-again",
              label: "Check again",
              section: "Not found",
              help: "Look for this project's folder again, for example after connecting its drive. Nothing changes if it's still missing.",
              icon: <RefreshCcw size={15} />,
              onSelect: () => void checkProjectAgain(project)
            },
            ...(mutationAvailable ? [{
              id: "locate",
              label: "Locate…",
              help: "Find where this project's folder went, or choose it. Its notes, comments and history stay with it.",
              icon: <Search size={15} />,
              onSelect: () => void locateProject(project)
            }] : [])
          ] : []),
          {
            id: "open",
            label: "Open project",
            section: "Open",
            help: `Open ${project.name} on its Project docs tab.`,
            icon: <FolderOpen size={15} />,
            onSelect: () => selectProject(project.id)
          },
          ...(!isDemoProject(project) && !isMarkedLocation(projectLocations[project.id]) ? [{
            id: "show-in-explorer",
            label: "Show in File Explorer",
            help: `Open ${project.name}'s folder in File Explorer.`,
            icon: <FolderOpen size={15} />,
            onSelect: () => void revealProjectWithSystem(project.id)
          }] : []),
          ...(mutationAvailable && !isDemoProject(project) && !isMarkedLocation(projectLocations[project.id]) ? [{
            id: "open-cli",
            label: "Open a tool here",
            // This project's own tools, not the open project's: the menu is built for the
            // project that was right-clicked, and right-clicking does not open it.
            help: cliToolCache[project.id]?.primaryId
              ? cliShortcutProjectHelp(project.name, cliToolCache[project.id].chosen[0]?.label ?? null)
              : "Open this project's tools: start the one it opens, or choose which ones it offers.",
            icon: <TerminalSquare size={15} />,
            onSelect: () => {
              if (cliToolCache[project.id]?.primaryId) {
                void openProjectCliWithSystem(project.id);
                return;
              }
              selectProject(project.id);
              setCliToolsTarget(project);
            }
          }] : []),
          {
            id: "pin",
            label: project.pinned ? "Unpin" : "Pin",
            help: project.pinned ? `Remove ${project.name} from Pinned. No project files are changed.` : `Keep ${project.name} in Pinned for quick access. No project files are changed.`,
            icon: project.pinned ? <PinOff size={15} /> : <Pin size={15} />,
            onSelect: () => updateProjectPin(project)
          },
          ...(isDemoProject(project)
            ? [{
                id: "hide-demos",
                label: "Hide example projects",
                section: "Display",
                help: "Hide the built-in example projects from the sidebar. Nothing is removed.",
                icon: <Eye size={15} />,
                onSelect: () => setShowDemoProjects(false)
              }]
            : root
              ? [
                {
                  id: "rescan",
                  label: "Re-scan",
                  section: "Scanning",
                  help: `Scan ${project.name} again to update Code Hangar's list. Scanning only reads your files.`,
                  icon: <RefreshCcw size={15} />,
                  disabled: !root || isScanning || isMarkedLocation(projectLocations[project.id]),
                  disabledReason: isScanning
                    ? `Off while Code Hangar scans ${project.name}.`
                    : `Off because the folder of ${project.name} can't be found right now. Check it in Settings › Project folders.`,
                  onSelect: () => root ? void startRootScan(root.id) : undefined
                },
                {
                  id: "toggle-root",
                  label: root?.enabled ? "Pause scanning" : "Resume scanning",
                  help: root?.enabled ? `Stop future scans of ${project.name}. What's already in Code Hangar's list stays.` : `Let Code Hangar scan ${project.name} again.`,
                  icon: <Database size={15} />,
                  disabled: !root || (root.enabled && isScanning),
                  disabledReason: `Off while Code Hangar scans ${project.name}. You can pause it once the scan ends.`,
                  onSelect: () => root ? void toggleRoot(root) : undefined
                },
                // "Remove…" already offers removing it from Code Hangar alone:
                // this item stays only in the edition without it.
                ...(mutationAvailable ? [] : [{
                  id: "unregister",
                  label: "Remove from Code Hangar",
                  section: "Remove",
                  help: `Asks first, then removes ${project.name} from Code Hangar. Its folder and files stay where they are. You choose whether to keep your notes and comments.`,
                  icon: <X size={15} />,
                  disabled: !root || isScanning,
                  disabledReason: `Off while Code Hangar scans ${project.name}. You can remove it once the scan ends.`,
                  danger: true,
                  onSelect: () => root ? void unregisterRoot(root.id) : undefined
                }])
                ]
              : mutationAvailable ? [] : [
                  {
                    id: "remove-orphan",
                    label: "Remove from Code Hangar",
                    section: "Remove",
                    help: `Asks first, then removes ${project.name} from Code Hangar. Its folder and files stay where they are. You choose whether to keep your notes and comments.`,
                    icon: <X size={15} />,
                    danger: true,
                    onSelect: () => void removeOrphanProject(project)
                  }
                ]),
          ...(mutationAvailable
            ? [{
                id: "remove-project",
                label: "Remove…",
                section: "Remove",
                help: `Choose where ${project.name} is removed from: your AI apps, Code Hangar, or also moving its files to a recovery folder after a backup.`,
                icon: <Plug size={15} />,
                danger: true,
                onSelect: () => setRemoveProjectTarget(project)
              }]
            : []),
          {
            id: "copy-path",
            label: "Copy path",
            section: "Copy",
            help: `Copy the folder path of ${project.name}.`,
            icon: <Copy size={15} />,
            onSelect: () => void copyPath(projectRootPath(project))
          }
        ]
      });
    },
    [checkProjectAgain, copyPath, cliToolCache, locateProject, mutationAvailable, openProjectCliWithSystem, projectLocations, projectRootPath, revealProjectWithSystem, rootIsScanning, roots, removeOrphanProject, selectProject, startRootScan, toggleRoot, unregisterRoot, updateProjectPin]
  );

  // Stable identities for the sidebar project rows. selectProject/showProjectMenu
  // depend on navigation/route state (via pushWorkspaceRoute → currentWorkspaceRoute)
  // and so change on most App renders, which would defeat ProjectRow's memo. These
  // thin wrappers always call the latest handler through a ref, so the row's
  // onSelect/onContextMenu props stay referentially stable and the project list
  // skips re-rendering when unrelated App state changes.
  const selectProjectRef = useRef(selectProject);
  selectProjectRef.current = selectProject;
  const showProjectMenuRef = useRef(showProjectMenu);
  showProjectMenuRef.current = showProjectMenu;
  const rowSelectProject = useCallback((projectId: number) => selectProjectRef.current(projectId), []);
  const rowShowProjectMenu = useCallback(
    (project: ProjectSummary, event: MouseEvent<HTMLElement>) => showProjectMenuRef.current(project, event),
    []
  );
  // Same stable-identity treatment for the memoized sidebar session groups: their
  // openSession/onOpenProject props otherwise change on every navigation (route
  // state), re-rendering all groups whenever an unrelated view changes.
  const openSessionRef = useRef(openSession);
  openSessionRef.current = openSession;
  const rowOpenSession = useCallback((session: SessionDiscoveryCandidate) => openSessionRef.current(session), []);

  const showSessionMenu = useCallback((session: SessionDiscoveryCandidate, event: MouseEvent<HTMLElement>) => {
    event.preventDefault();
    event.currentTarget.focus({ preventScroll: true });
    const linkedProjectId = session.linkedRegisteredProjectIds[0] ?? null;
    const anchor = contextMenuCoordinates(event.clientX, event.clientY, event.currentTarget.getBoundingClientRect());
    setContextMenu({
      x: anchor.x,
      y: anchor.y,
      label: session.displayName,
      items: [
        {
          id: "open-session",
          label: "Open conversation",
          section: "Open",
          help: "Open this AI conversation in Code Hangar. Opening it only reads it.",
          icon: <MessageSquare size={15} />,
          onSelect: () => rowOpenSession(session)
        },
        ...(linkedProjectId ? [{
          id: "open-session-project",
          label: "Open its project",
          help: "Open the project this conversation worked in, matched by its folder.",
          icon: <FolderOpen size={15} />,
          onSelect: () => selectProject(linkedProjectId)
        }] : []),
        {
          id: "show-session-in-explorer",
          label: "Show in File Explorer",
          help: "Open the folder where your AI app saved this conversation, with its file selected. Code Hangar doesn't open the file.",
          icon: <FolderOpen size={15} />,
          onSelect: () => void revealSessionWithSystem(session.path)
        },
        {
          id: "copy-session-path",
          label: "Copy path",
          section: "Copy",
          help: "Copy the path of the file this conversation is saved in.",
          icon: <Copy size={15} />,
          onSelect: () => void copyPath(session.path)
        }
      ]
    });
  }, [copyPath, revealSessionWithSystem, rowOpenSession, selectProject]);

  const showTabMenu = useCallback(
    (tab: OpenTab, event: MouseEvent<HTMLElement>) => {
      event.preventDefault();
      event.currentTarget.focus({ preventScroll: true });
      const tabIndex = tabs.findIndex((candidate) => candidate.nodeId === tab.nodeId);
      const hasTabsLeft = tabIndex > 0;
      const hasTabsRight = tabIndex >= 0 && tabIndex < tabs.length - 1;
      const hasOtherProjectTabs = tabs.some((candidate) => candidate.projectId !== tab.projectId);
      const hasOtherTabs = tabs.length > 1;
      const anchor = contextMenuCoordinates(event.clientX, event.clientY, event.currentTarget.getBoundingClientRect());
      setContextMenu({
        x: anchor.x,
        y: anchor.y,
        label: tab.label,
        items: [
          {
            id: "show-tab-in-explorer",
            label: "Show in File Explorer",
            section: "File",
            help: `Open the containing folder and select ${tab.label}.`,
            icon: <FolderOpen size={15} />,
            onSelect: () => void revealNodeWithSystem(tab.nodeId)
          },
          {
            id: "copy-tab-path",
            label: "Copy path",
            help: `Copy the full local path for ${tab.label}.`,
            icon: <Copy size={15} />,
            onSelect: () => void copyNodePath(tab.nodeId, tab.path)
          },
          { id: "close", label: "Close tab", section: "Tabs", icon: <X size={15} />, onSelect: () => void closeTab(tab.nodeId) },
          {
            id: "close-left",
            label: "Close tabs to the left",
            icon: <ArrowLeft size={15} />,
            disabled: !hasTabsLeft,
            disabledReason: "Off: no tab is open to the left of this one.",
            onSelect: () => void closeTabsToSide(tab.nodeId, "left")
          },
          {
            id: "close-right",
            label: "Close tabs to the right",
            icon: <ArrowRight size={15} />,
            disabled: !hasTabsRight,
            disabledReason: "Off: no tab is open to the right of this one.",
            onSelect: () => void closeTabsToSide(tab.nodeId, "right")
          },
          {
            id: "close-other-projects",
            label: "Close tabs from other projects",
            icon: <FolderOpen size={15} />,
            disabled: !hasOtherProjectTabs,
            disabledReason: "Off: every open tab is from this project.",
            onSelect: () => void closeTabsOutsideProject(tab.projectId, tab.nodeId)
          },
          { id: "close-others", label: "Close all other tabs", icon: <PanelLeft size={15} />, disabled: !hasOtherTabs, disabledReason: "Off: this is the only open tab.", onSelect: () => void closeOtherTabs(tab.nodeId) },
          { id: "close-all", label: "Close all tabs", icon: <X size={15} />, onSelect: closeAllTabs }
        ]
      });
    },
    [closeAllTabs, closeOtherTabs, closeTab, closeTabsOutsideProject, closeTabsToSide, copyNodePath, revealNodeWithSystem, tabs]
  );

  /** A row menu a view builds itself (Find projects candidates, Recovery files). */
  const showRowMenu = useCallback((event: MouseEvent<HTMLElement>, label: string, items: ContextMenuItem[]) => {
    event.preventDefault();
    event.currentTarget.focus({ preventScroll: true });
    const anchor = contextMenuCoordinates(event.clientX, event.clientY, event.currentTarget.getBoundingClientRect());
    setContextMenu({ x: anchor.x, y: anchor.y, label, items });
  }, []);
  const copyRowPath = useCallback((path: string) => void copyPath(path), [copyPath]);
  // Explorer colors a folder Find all suggested but that isn't added yet.
  const explorerProjectsKey = useMemo(() => projects.map((project) => explorerPathKey(project.path)).sort().join("|"), [projects]);
  const explorerLooksLikePaths = useMemo(() => new Set(
    (projectDiscoveryReport?.candidates ?? [])
      .filter((candidate) => !candidate.alreadyRegistered)
      .map((candidate) => explorerPathKey(candidate.path))
  ), [projectDiscoveryReport]);

  const showFileMenu = useCallback(
    (
      item: { nodeId: number; projectId?: number | null; path: string; label: string; itemKind?: string },
      event: MouseEvent<HTMLElement>
    ) => {
      event.preventDefault();
      event.currentTarget.focus({ preventScroll: true });
      const isPinned = item.projectId != null && pinnedItems.some((pinned) => (
        pinned.nodeId === item.nodeId
        && pinned.projectId === item.projectId
        && pinned.itemKind === "file"
      ));
      const capabilities = fileContextCapabilities(item.path, item.itemKind);
      const anchor = contextMenuCoordinates(event.clientX, event.clientY, event.currentTarget.getBoundingClientRect());
      setContextMenu({
        x: anchor.x,
        y: anchor.y,
        label: item.label,
        items: [
          {
            id: "open",
            label: "View in Code Hangar",
            section: "Open",
            help: `View ${item.label} in Code Hangar without opening another app.`,
            icon: capabilities.isDirectory ? <FolderOpen size={15} /> : <FileText size={15} />,
            onSelect: () => void openNodeInTree(item.nodeId, { projectId: item.projectId })
          },
          {
            id: "show-in-explorer",
            label: "Show in File Explorer",
            help: item.itemKind === "directory"
              ? `Open ${item.label} in File Explorer.`
              : `Open the containing folder and select ${item.label}.`,
            icon: <FolderOpen size={15} />,
            onSelect: () => void revealNodeWithSystem(item.nodeId)
          },
          ...(capabilities.canOpenWithDefaultApp ? [{
            id: "open-system",
            label: "Open with default app",
            help: `Open ${item.label} in the app Windows uses for this type of file.`,
            icon: <FileText size={15} />,
            onSelect: () => void openNodeWithSystem(item.nodeId)
          }] : []),
          ...(capabilities.canViewSource ? [{
            id: "open-source",
            label: "View source",
            help: `Show the plain text of ${item.label} in Code Hangar.`,
            icon: <TerminalSquare size={15} />,
            onSelect: () => void openNodeInTree(item.nodeId, { mode: "source", projectId: item.projectId })
          }] : []),
          ...(connectorBuild && capabilities.canUseAi
            ? [
                {
                  id: "explain-code",
                  label: "Explain file with AI",
                  section: "AI tools",
                  help: "Open Explain with AI for this file. Private files and secrets are refused before anything is sent.",
                  icon: <Sparkles size={15} />,
                  onSelect: () => openExplain({ kind: "file", nodeId: item.nodeId, path: item.path, initialLens: "explain" as const })
                },
                {
                  id: "review-code",
                  label: "Check file for risks with AI",
                  help: "Ask the AI you set up for a checklist of possible mistakes and questions. It can't edit the file or run anything.",
                  icon: <ListChecks size={15} />,
                  onSelect: () => openExplain({ kind: "file", nodeId: item.nodeId, path: item.path, initialLens: "review" as const })
                }
              ]
            : []),
          ...(!shellViewer && item.projectId != null && !capabilities.isDirectory && !capabilities.isLink ? [{
            id: "pin",
            label: isPinned ? "Unpin" : "Pin",
            section: "More tools",
            help: isPinned ? `Remove ${item.label} from Pinned.` : `Keep ${item.label} in Pinned for quick access.`,
            icon: isPinned ? <PinOff size={15} /> : <Pin size={15} />,
            onSelect: () => updateFilePin(item.nodeId, item.projectId as number, item.label, isPinned)
          }] : []),
          ...(!shellViewer ? [{
            id: "review-impact",
            label: "Review & clean",
            section: "More tools",
            help: `Run a cleanup check on ${item.label}: what links to it and what's private. Checking changes nothing.`,
            icon: <ListChecks size={15} />,
            onSelect: () => {
              if (item.projectId) selectProject(item.projectId);
              setPlanTargetNode({ nodeId: item.nodeId, label: item.label, kind: item.itemKind ?? "file" });
              showReview();
              void buildPreviewPlan(item.nodeId);
            }
          }] : []),
          {
            id: "copy-path",
            label: "Copy path",
            section: "Copy",
            help: `Copy the full path of ${item.label}.`,
            icon: <Copy size={15} />,
            onSelect: () => void copyNodePath(item.nodeId, item.path)
          }
        ]
      });
    },
    [buildPreviewPlan, connectorBuild, copyNodePath, openExplain, openNodeInTree, openNodeWithSystem, pinnedItems, revealNodeWithSystem, selectProject, shellViewer, showReview, updateFilePin]
  );

  const showForgottenProjectMenu = useCallback(
    (candidate: LostProjectCandidates["candidates"][number], event: MouseEvent<HTMLElement>) => {
      event.preventDefault();
      event.currentTarget.focus({ preventScroll: true });
      const anchor = contextMenuCoordinates(event.clientX, event.clientY, event.currentTarget.getBoundingClientRect());
      setContextMenu({
        x: anchor.x,
        y: anchor.y,
        label: candidate.displayName,
        items: [
          {
            id: "open-project",
            label: "Open project",
            section: "Open",
            help: `Open ${candidate.displayName} on its Project docs tab.`,
            icon: <FolderOpen size={15} />,
            onSelect: () => selectProject(candidate.projectId)
          },
          {
            id: "show-in-explorer",
            label: "Show in File Explorer",
            help: `Open ${candidate.displayName} in File Explorer.`,
            icon: <FolderOpen size={15} />,
            onSelect: () => candidate.nodeId != null
              ? void revealNodeWithSystem(candidate.nodeId)
              : void revealProjectWithSystem(candidate.projectId)
          },
          {
            id: "review-impact",
            label: "Review & clean",
            section: "More tools",
            help: `Run a cleanup check on ${candidate.displayName}: what uses it and what's private. Checking changes nothing.`,
            icon: <ListChecks size={15} />,
            onSelect: () => {
              selectProject(candidate.projectId);
              if (candidate.candidateKind === "folder" && candidate.nodeId != null) {
                setPlanTargetNode({ nodeId: candidate.nodeId, label: candidate.displayName, kind: "directory" });
                showReview();
                void buildPreviewPlan(candidate.nodeId);
              } else {
                setPlanTargetNode(null);
                showReview();
                void buildPreviewPlan(candidate.projectId);
              }
            }
          },
          {
            id: "copy-path",
            label: "Copy path",
            section: "Copy",
            help: `Copy the folder path of ${candidate.displayName}.`,
            icon: <Copy size={15} />,
            onSelect: () => void copyPath(candidate.path)
          }
        ]
      });
    },
    [buildPreviewPlan, copyPath, revealNodeWithSystem, revealProjectWithSystem, selectProject, showReview]
  );

  const showTreeMenu = useCallback(
    (item: NavItem, event: MouseEvent<HTMLElement>) => {
      event.preventDefault();
      event.currentTarget.focus({ preventScroll: true });
      const path = item.displayPath || item.path;
      const isPinned = Boolean(item.nodeId && pinnedItems.some((pinned) => (
        pinned.nodeId === item.nodeId
        && pinned.projectId === item.projectId
        && pinned.itemKind === "file"
      )));
      const capabilities = fileContextCapabilities(path, item.itemKind);
      const anchor = contextMenuCoordinates(event.clientX, event.clientY, event.currentTarget.getBoundingClientRect());
      setContextMenu({
        x: anchor.x,
        y: anchor.y,
        label: item.displayName,
        items: [
          // A folder's click already explains it and its arrow opens it, so the menu
          // repeats neither.
          ...(capabilities.isDirectory
            ? []
            : [{
                id: "view",
                label: "View in Code Hangar",
                section: "Open",
                icon: <Eye size={15} />,
                disabled: !item.nodeId,
                disabledReason: notInListReason(item.displayName),
                help: `Show ${item.displayName} here in Code Hangar.`,
                onSelect: () => item.nodeId
                  ? void openNodeInTree(item.nodeId, { projectId: item.projectId })
                  : undefined
              }]),
          {
            id: "show-in-explorer",
            label: "Show in File Explorer",
            icon: <FolderOpen size={15} />,
            disabled: !item.nodeId,
            disabledReason: notInListReason(item.displayName),
            help: item.itemKind === "directory"
              ? `Open folder ${item.displayName} in File Explorer.`
              : `Open the containing folder and select ${item.displayName}.`,
            onSelect: () => void revealNodeWithSystem(item.nodeId)
          },
          ...(capabilities.canOpenWithDefaultApp ? [{
            id: "open-system",
            label: "Open with default app",
            icon: <FileText size={15} />,
            disabled: !item.nodeId,
            disabledReason: notInListReason(item.displayName),
            help: `Open ${item.displayName} in the app Windows uses for this type of file.`,
            onSelect: () => void openNodeWithSystem(item.nodeId)
          }] : []),
          ...(capabilities.canViewSource ? [{
            id: "open-source",
            label: "View source",
            help: `Show the plain text of ${item.displayName} in Code Hangar.`,
            icon: <TerminalSquare size={15} />,
            disabled: !item.nodeId,
            disabledReason: notInListReason(item.displayName),
            onSelect: () => item.nodeId
              ? void openNodeInTree(item.nodeId, { mode: "source", projectId: item.projectId })
              : undefined
          }] : []),
          ...(connectorBuild && item.nodeId && capabilities.canUseAi
            ? [
                {
                  id: "explain-code",
                  label: "Explain file with AI",
                  section: "AI tools",
                  help: "Open Explain with AI for this file. Private files and secrets are refused before anything is sent.",
                  icon: <Sparkles size={15} />,
                  onSelect: () => {
                    if (item.nodeId) openExplain({ kind: "file", nodeId: item.nodeId, path, initialLens: "explain" as const });
                  }
                },
                {
                  id: "review-code",
                  label: "Check file for risks with AI",
                  help: "Ask the AI you set up for a checklist of possible mistakes and questions. It can't edit the file or run anything.",
                  icon: <ListChecks size={15} />,
                  onSelect: () => {
                    if (item.nodeId) openExplain({ kind: "file", nodeId: item.nodeId, path, initialLens: "review" as const });
                  }
                }
              ]
            : []),
          ...(!shellViewer && !capabilities.isDirectory && !capabilities.isLink ? [{
            id: "pin",
            label: isPinned ? "Unpin" : "Pin",
            section: "More tools",
            help: isPinned ? `Remove ${item.displayName} from Pinned.` : `Keep ${item.displayName} in Pinned for quick access.`,
            icon: isPinned ? <PinOff size={15} /> : <Pin size={15} />,
            disabled: !item.nodeId,
            disabledReason: notInListReason(item.displayName),
            onSelect: () => item.nodeId
              ? updateFilePin(item.nodeId, item.projectId, item.displayName, isPinned)
              : undefined
          }] : []),
          ...(!shellViewer ? [{
            id: "review-impact",
            label: "Review & clean",
            section: "More tools",
            help: `Run a cleanup check on ${item.displayName}: what links to it and what's private. Checking changes nothing.`,
            icon: <ListChecks size={15} />,
            disabled: !item.nodeId,
            disabledReason: `${notInListReason(item.displayName)} Run the cleanup check on the whole project instead.`,
            onSelect: () => {
              if (!item.nodeId) return;
              setPlanTargetNode({ nodeId: item.nodeId, label: item.displayName, kind: item.itemKind });
              showReview();
              void buildPreviewPlan(item.nodeId);
            }
          }] : []),
          {
            id: "copy-path",
            label: "Copy path",
            section: "Copy",
            icon: <Copy size={15} />,
            help: `Copy the full path of ${item.displayName}.`,
            onSelect: () => void copyNodePath(item.nodeId, path)
          }
        ]
      });
    },
    [buildPreviewPlan, connectorBuild, copyNodePath, openExplain, openNodeInTree, openNodeWithSystem, pinnedItems, revealNodeWithSystem, shellViewer, showReview, updateFilePin]
  );

  // Right-click on a text selection inside the preview -> explicit AI reading and change tools.
  // With no selection (or in the Local edition) the default menu is left alone. The selection is
  // capped and gated server-side on the exact bytes (secrets refused) before anything is sent.
  const showPreviewSelectionMenu = useCallback(
    (event: MouseEvent<HTMLElement>) => {
      if (!connectorBuild) return;
      // No node, transiently-revealed sensitive content, or a size-capped preview: don't offer to
      // send/rewrite the selection (a truncated buffer would truncate the file on a later Save).
      // The backend re-resolves and re-gates the origin path too, so this is belt-and-suspenders.
      if (!preview?.nodeId || preview.nodeId <= 0 || preview.wasRevealed || preview.truncated) return;
      const selected = (window.getSelection()?.toString() ?? "").trim();
      if (!selected) return;
      event.preventDefault();
      event.currentTarget.focus({ preventScroll: true });
      const nodeId = preview.nodeId;
      const snippet = selected.slice(0, 16000);
      const anchor = contextMenuCoordinates(event.clientX, event.clientY, event.currentTarget.getBoundingClientRect());
      setContextMenu({
        x: anchor.x,
        y: anchor.y,
        label: "AI tools for selected text",
        items: [
          {
            id: "explain-selection",
            label: "Explain selected text with AI",
            section: "Understand with AI",
            help: "Ask the AI you set up to explain the selected text. It's checked for secrets before anything is sent.",
            icon: <Sparkles size={15} />,
            onSelect: () => openExplain({ kind: "text", nodeId, snippet, label: "Selected text", initialLens: "explain" })
          },
          {
            id: "review-selection",
            label: "Check selected text for risks with AI",
            help: "Ask the AI you set up for a checklist of possible mistakes in the selected text. Nothing is edited or run.",
            icon: <ListChecks size={15} />,
            onSelect: () => openExplain({ kind: "text", nodeId, snippet, label: "Selected text", initialLens: "review" })
          },
          {
            id: "rewrite-selection",
            label: changesUnlocked ? "Suggest a change" : "Suggest a change (editing is off)",
            section: "Change this text",
            help: changesUnlocked
              ? "Ask the AI you set up for one replacement. Secrets are blocked, and the file doesn't change until you review the before and after and save it."
              : "Editing is off for this project. Choosing this first asks you to turn on editing.",
            icon: <Wand2 size={15} />,
            danger: true,
            onSelect: () => {
              if (!preview) return;
              openRewrite({ nodeId, projectId: preview.projectId, snippet, label: "Selected text" }, preview.displayName);
            }
          }
        ]
      });
    },
    [changesUnlocked, connectorBuild, openExplain, openRewrite, preview, setContextMenu]
  );

  // A finished scan offers one next step: open what was scanned. It is read
  // through a ref so the scan poll never restarts when navigation changes.
  const openScannedProjectsRef = useRef<(scan: { rootIds: readonly number[]; rootPaths: readonly string[] }) => void>(() => undefined);
  openScannedProjectsRef.current = (scan) => {
    const scanned = projectsInScan({ rootIds: [...scan.rootIds], rootPaths: scan.rootPaths }, projects);
    if (scanned.length === 1) selectProject(scanned[0].id);
    else showOverview();
  };

  useEffect(() => {
    if (!runningJobKey) return;
    const runningJobIds = runningJobKey.split("|");
    let cancelled = false;
    let timer: number | null = null;
    const schedule = (delay: number) => {
      if (!cancelled) timer = window.setTimeout(() => void poll(), delay);
    };
    const poll = async () => {
      try {
        const statuses = await Promise.all(runningJobIds.map((jobId) => api.scanStatus(jobId)));
        if (cancelled) return;
        let finished = false;
        for (const status of statuses) {
          const previousAnnouncement = scanAnnouncementSnapshotsRef.current[status.jobId];
          const announcementKind = scanStatusAnnouncementKind(previousAnnouncement, status);
          scanAnnouncementSnapshotsRef.current = mergeScanStatusSnapshot(
            scanAnnouncementSnapshotsRef.current,
            status
          );
          setScanStatus(status);
          const progress = scanProgressParts(status);
          if (announcementKind) {
            const message = status.error && announcementKind === "error" && status.error !== status.message
              ? `${status.message.replace(/[.:]\s*$/, "")}: ${presentBackendMessage(status.error).reason}.`
              : status.message;
            setStatusText(
              announcementKind === "terminal"
                ? `${message.replace(/[.:]\s*$/, "")}: ${progress.countText}`
                : message
            );
          }
          if (!["running", "cancelling"].includes(status.state)) {
            finished = true;
          }
          if (status.state === "completed"
            && shouldCelebrateStandaloneScan(status.jobId, deepScanProgress?.scanJobId)
            && !celebratedJobsRef.current.has(status.jobId)) {
            celebratedJobsRef.current.add(status.jobId);
            setScanCelebration({
              files: status.scannedFiles,
              durationMs: Math.max(0, status.updatedAtMs - status.startedAtMs),
              nonce: Date.now()
            });
            // Viewer scans belong to a temporary look, not to your projects.
            const viewerRootId = shellViewerRef.current?.rootId ?? null;
            if (viewerRootId === null || !status.rootIds.includes(viewerRootId)) {
              const scanned = { rootIds: [...status.rootIds], rootPaths: [...status.rootPaths] };
              showMoment({
                title: "Scan finished",
                detail: "Code Hangar's list is up to date for what was scanned. Scanning only reads your files.",
                action: {
                  label: scanned.rootIds.length === 1 ? "Open the project" : "Open your projects",
                  run: () => openScannedProjectsRef.current(scanned)
                }
              });
            }
          }
        }
        if (finished) {
          await refreshAfterScanFinish();
          // Re-poll the watcher immediately so a just-scanned project drops its
          // "changed/needs scan" badge now instead of waiting for the next watcher interval.
          void refreshWatcherStatus();
          return;
        }
        schedule(document.hidden ? 2_000 : 500);
      } catch (error) {
        if (cancelled) return;
        // The poll reschedules itself, so say that instead of the presenter's "try again".
        setStatusText(`Couldn't update the scan progress: ${presentBackendError(error).reason}. Code Hangar keeps trying.`);
        schedule(document.hidden ? 4_000 : 1_500);
      }
    };
    schedule(0);
    return () => {
      cancelled = true;
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [deepScanProgress?.scanJobId, refreshAfterScanFinish, refreshWatcherStatus, showMoment, runningJobKey, setScanStatus]);

  useEffect(() => {
    if (!scanCelebration) return;
    const timer = window.setTimeout(
      () => setScanCelebration(null),
      appearance.reduceMotion ? 1400 : 2200
    );
    return () => window.clearTimeout(timer);
  }, [appearance.reduceMotion, scanCelebration]);

  const RightWorkspace = isProjectLayout ? InspectorPane : ToolWorkspace;
  const rightWorkspaceScrollKey = isProjectLayout
    ? undefined
    : primaryView === "discover"
      ? `discover:${discoverView}`
      : primaryView === "settings"
        ? `settings:${settingsView}`
        : primaryView;
  // Each pane has its own error boundary. Moving to another project, tab,
  // file or tool gives the pane a new key, which clears its error by itself.
  const sidebarPanelKey = sidebarMode;
  const centerPanelKey = `${primaryView}:${selectedProjectId ?? ""}:${projectView}:${previewSession?.path ?? ""}:${preview?.nodeId ?? ""}`;
  const rightPanelKey = `${primaryView}:${discoverView}:${settingsView}:${rightPaneView}:${selectedProjectId ?? ""}:${inspectorPreview?.nodeId ?? ""}`;
  // The collapse buttons sit outside each pane's error boundary, so a pane that
  // breaks, even while collapsed, still has its Show / Hide button.
  const sidebarCollapseButton = (
    <button
      className="pane-collapse-button left"
      type="button"
      aria-label={leftPaneCollapsedForLayout ? "Show the sidebar" : "Hide the sidebar"}
      data-help={leftPaneCollapsedForLayout ? "Show the sidebar with your projects and the main menu." : "Hide the sidebar to make more room. The Menu button at the top left still opens every section."}
      onClick={() => {
        if (leftPaneCollapsedForLayout) {
          setProjectSidebarFocus(false);
          setPaneCollapsed((current) => ({ ...current, left: false }));
          return;
        }
        setPaneCollapsed((current) => ({ ...current, left: true }));
      }}
    >
      {leftPaneCollapsedForLayout ? <ChevronRight size={16} /> : <ChevronLeft size={16} />}
    </button>
  );
  const detailsCollapseButton = (
    <button
      className="pane-collapse-button right"
      type="button"
      aria-label={rightPaneCollapsedForLayout ? "Show the details pane" : "Hide the details pane"}
      data-help={rightPaneCollapsedForLayout ? "Show details about the file or folder you have open." : "Hide the details pane to make more room for the project."}
      onClick={() => {
        if (rightPaneCollapsedForLayout) {
          setPaneCollapsed((current) => ({ ...current, right: false }));
          setProjectInspectorExpanded(true);
          setDetailsClosedForDocument(false);
          return;
        }
        if (projectInspectorAutoCollapse) {
          setProjectInspectorExpanded(false);
          return;
        }
        setPaneCollapsed((current) => ({ ...current, right: true }));
      }}
    >
      {rightPaneCollapsedForLayout ? <ChevronLeft size={16} /> : <ChevronRight size={16} />}
    </button>
  );

  // A start over waiting for a restart, for the running-tasks panel: read at
  // start, when the window comes back to the front, and now and then.
  const [startOverWaiting, setStartOverWaiting] = useState(false);
  const refreshStartOverWaiting = useCallback(() => {
    void api.startOverStatus().then((status) => setStartOverWaiting(Boolean(status?.waiting)), () => undefined);
  }, []);
  useEffect(() => {
    refreshStartOverWaiting();
    const timer = window.setInterval(refreshStartOverWaiting, 30_000);
    window.addEventListener("focus", refreshStartOverWaiting);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", refreshStartOverWaiting);
    };
  }, [refreshStartOverWaiting]);
  // The same cancel as Settings › Project folders' Cancel start over.
  const cancelWaitingStartOver = useCallback(async () => {
    try {
      const result = await api.cancelStartOver();
      if (result.cancelled) takeStartOverNotice();
      setStatusText(startOverCancelMessage(result));
    } catch (error) {
      setStatusText(backendErrorLine(error, "cancel the start over"));
    }
    refreshStartOverWaiting();
  }, [refreshStartOverWaiting]);

  // The running-tasks panel reads each source where it already lives; it keeps no copy.
  const runningTaskSources: RunningTaskSources = {
    runningMutation,
    mutationBusy,
    mutationProgress,
    restoreAllProgress,
    finalRemove: { jobId: finalRemoveJobId, batchId: finalRemoveBatchId, executionUnknown: finalRemoveExecutionUnknown, finished: Boolean(finalRemoveResult), progress: finalRemoveProgress, reason: finalRemoveUnavailableReason },
    scans: scanStatusList,
    deepScan: deepScanProgress,
    check: { running: planLoading, jobId: planJobId, status: planJobStatus, targetLabel: planTargetNode && planTargetNode.nodeId === planJobStatus?.targetNodeId ? planTargetNode.label : null },
    aiTasks,
    aiRequestsWaiting,
    startOverWaiting,
    aiAppActions
  };
  const runningTaskActions: RunningTaskActions = {
    stopMutation: cancelMutation,
    stopRestoreAll,
    stopFinalRemove: stopFinalRemoveBatch,
    stopScan: cancelScan,
    stopCheck: cancelPreviewPlan,
    stopCodex: connectorFrontendBuild ? async () => (await requireConnectorApi()).aiCodexCancel() : undefined,
    showDeepScan: () => setDeepScanOverlayVisible(true),
    stopDeepScan,
    nameScan: (jobId) => scanStatuses[jobId] ? scanTargetName(scanStatuses[jobId], projects) : null,
    openRecovery: showRecovery,
    openAiRequests: () => openAiRequestsRef.current(),
    cancelStartOver: cancelWaitingStartOver,
    stopAiAppAction: connectorFrontendBuild ? async (id: number) => (await requireConnectorApi()).aiAppActionStop(id) : undefined,
    confirm: requestConfirm
  };

  return (
    <FileActionsHelpContext.Provider value={fileActions}>
    <div
      className="app-shell"
      style={appShellStyle}
      data-theme={themeMode}
      data-font-size={appearance.fontSize}
      data-density={appearance.density}
      data-contrast={appearance.contrast}
      data-reduce-motion={appearance.reduceMotion ? "true" : "false"}
      onMouseOver={updateHoverHelp}
      onFocus={updateHoverHelp}
      onClick={refreshHoverHelpAfterAction}
      onKeyDown={() => setHoverHelp(null)}
      onMouseLeave={() => setHoverHelp(null)}
    >
      <button
        type="button"
        className="skip-to-content"
        onClick={() => {
          if (!focusPageContent()) setStatusText("There is no page to skip to right now.");
        }}
        data-help="Jump past the top bar and the sidebar, straight to the page."
      >
        Skip to content
      </button>
      {scanCelebration ? (
        <div
          className="scan-celebration"
          aria-hidden="true"
          key={scanCelebration.nonce}
          data-help="A scan just finished. This summary clears on its own."
        >
          <span className="scan-celebration-spark"><CheckCircle2 size={16} /></span>
          <span>
            Scan finished · <strong><CountUp value={scanCelebration.files} reduceMotion={appearance.reduceMotion} /></strong> {scanCelebration.files === 1 ? "file or folder" : "files and folders"}
            <span className="scan-celebration-sub"> in {scanCelebration.durationMs < 1000 ? "under a second" : formatScanDuration(scanCelebration.durationMs)}</span>
          </span>
        </div>
      ) : null}
      <header className="topbar">
        <div className={`brand ${leftPaneCollapsedForLayout || sidebarScrolled ? "brand-nav-hint" : ""}`}>
          <NavigationFlyout
            primaryView={primaryView} discoverView={discoverView}
            disabled={viewerActive}
            onOverview={showOverview}
            onDiscover={() => selectedProjectId === null ? showDiscover("organize") : showReview()}
            onRecovery={showRecovery}
            onSettings={openSettingsFromNavigation}
            settingsBadge={aiRequestsBadge}
          />
          <div className="brand-text">
            <strong>Code Hangar</strong>
            <span>Find, understand and tidy your AI projects</span>
          </div>
          {frontendEditionLabel ? (
            <small
              className={`brand-edition brand-edition--${connectorFrontendBuild ? "connector" : "local"}`}
              aria-label={`This version of Code Hangar: ${frontendEditionLabel}`}
            >
              {frontendEditionLabel}
            </small>
          ) : null}
          {/* When the sidebar folds away (for example in Review & clean), the
              main destinations stay one click away in the top bar as well as
              in the Menu button. */}
          {showTopbarNav || leftPaneCollapsedForLayout ? (
            <nav className="topbar-nav" aria-label="Quick navigation">
              <PrimaryNavButtons
                primaryView={primaryView} discoverView={discoverView}
                iconsOnly
                disabled={viewerActive}
                onOverview={showOverview}
                onDiscover={() => selectedProjectId === null ? showDiscover("organize") : showReview()}
                onRecovery={showRecovery}
                onSettings={openSettingsFromNavigation}
                settingsBadge={aiRequestsBadge}
                settingsHelp={SETTINGS_NAV_HELP}
              />
            </nav>
          ) : null}
        </div>
        <ExplorerMeasureTasks signal={explorerMeasureSignal} />
        <RunningTasksButton sources={runningTaskSources} actions={runningTaskActions} />
        <div className="topbar-actions">
          <button className="icon-button" type="button" onClick={goBack} disabled={viewerActive || (viewBackStack.length === 0 && backStack.length === 0)} aria-label="Back" data-help={viewerActive ? "Exit Viewer first to move back through your screens." : "Go back to the previous screen, or to the previous file when there's no earlier screen."}>
            <ArrowLeft size={17} />
          </button>
          <button className="icon-button" type="button" onClick={goForward} disabled={viewerActive || (viewForwardStack.length === 0 && forwardStack.length === 0)} aria-label="Forward" data-help={viewerActive ? "Exit Viewer first to move forward through your screens." : "Go forward to the next screen, or to the next file when there's no later screen."}>
            <ArrowRight size={17} />
          </button>
          <button ref={quickOpenButtonRef} className="toolbar-button" type="button" data-tour="tour-quick-open" onClick={(event) => openQuickOpen(event.currentTarget)} aria-label="Quick open" data-help="Jump to a project or file by typing part of its name or folder.">
            <Search size={16} />
            <span className="tb-label">Quick open</span>
            <kbd>Ctrl+P</kbd>
          </button>
          <button ref={commandButtonRef} className="toolbar-button" type="button" disabled={viewerActive} onClick={(event) => openCommandPalette(event.currentTarget)} aria-label="Commands" aria-keyshortcuts="Control+K" data-help={viewerActive ? "Exit Viewer first to use commands." : COMMANDS_BUTTON_HELP}>
            <Keyboard size={16} />
            <span className="tb-label">Commands</span>
            <kbd>Ctrl+K</kbd>
          </button>
          {primaryRunningScan ? <ResourceMeter /> : null}
          <button
            className="toolbar-button mode-toggle"
            type="button"
            role="switch"
            aria-label={DETAILED_VIEW_SWITCH_LABEL}
            aria-checked={advancedMode}
            onClick={() => {
              setAdvancedMode((current) => {
                const next = !current;
                setStatusText(next ? "Detailed view on. Extra numbers, filters and technical details are shown." : "Simple view on. Technical details are tucked away.");
                setHoverHelp(detailedViewSwitchHelp(next));
                return next;
              });
            }}
            data-help={detailedViewSwitchHelp(advancedMode)}
          >
            <SlidersHorizontal size={15} aria-hidden="true" />
            <span className="tb-label">{DETAILED_VIEW_SWITCH_LABEL}</span>
            <span className={`tb-switch ${advancedMode ? "on" : ""}`} aria-hidden="true" />
          </button>
          <button
            className="toolbar-button theme-toggle"
            type="button"
            aria-label={themeMode === "oled" ? "Switch to Light mode" : "Switch to OLED dark mode"}
            aria-pressed={themeMode === "oled"}
            onClick={() => {
              setThemeMode((current) => {
                const next = current === "oled" ? "light" : "oled";
                setStatusText(next === "oled" ? "Dark mode on." : "Light mode on.");
                setHoverHelp(next === "oled" ? "Dark mode is on. Large areas are true black, which saves power on OLED screens." : "Light mode is on. Click to switch to dark mode.");
                return next;
              });
            }}
            data-help={themeMode === "oled" ? "Dark mode is on. Click to switch to light mode." : "Light mode is on. Click to switch to dark mode (true black, good for OLED screens)."}
          >
            {themeMode === "oled" ? <Moon size={15} aria-hidden="true" /> : <Sun size={15} aria-hidden="true" />}
            <span className="tb-label">{themeMode === "oled" ? "Dark" : "Light"}</span>
            <span className={`tb-switch ${themeMode === "oled" ? "on" : ""}`} aria-hidden="true" />
          </button>
          <button
            className="toolbar-button guide-button"
            type="button"
            disabled={viewerActive}
            onClick={() => setLearningTutorialId(aiSettingsGuide ?? workspaceTutorialId(primaryView, projectView, discoverView, settingsView, connectorFrontendBuild))}
            aria-label="Guide this area"
            data-help={viewerActive ? "Exit Viewer first to open the step-by-step guide." : "Open a step-by-step guide for the screen you're on. The guide only explains; it changes nothing."}
          >
            <BookOpen size={15} />
            <span className="tb-label">Guide</span>
          </button>
          {unsavedDraftCount > 0 ? <button className="toolbar-button draft-indicator" type="button"
            onClick={() => setDraftsVisible(true)} aria-label={`${unsavedDraftCount} unsaved ${unsavedDraftCount === 1 ? "change" : "changes"}`}
            data-help="Edits you haven't saved to your files yet. Open the list to continue, copy or discard them.">
            <FileText size={15} /><span>{unsavedDraftCount} unsaved</span>
          </button> : null}
          <button className="toolbar-button primary" type="button" disabled={viewerActive} onClick={() => setAddProjectsVisible(true)} aria-label="Add projects" data-tour="tour-add-projects" data-help={viewerActive ? "Exit Viewer first to add projects." : "Find all my projects, search a folder or drive, or look at a folder without adding it."}>
            <FolderOpen size={16} />
            <span className="tb-label">Add projects</span>
          </button>
        </div>
      </header>

      {startupProgress.active && !shellOpenHasPriorityRef.current ? (
        <div className="startup-progress-card" role="status" aria-live="polite">
          <div className="startup-progress-copy">
            <strong>{startupProgress.label}</strong>
            <span>{startupProgress.detail}</span>
          </div>
          <div className="startup-progress-track" aria-hidden="true">
            <span style={{ width: `${startupProgress.progress}%` }} />
          </div>
        </div>
      ) : null}

      {recoveryFrozen && recoveryState?.pending ? (
        <div className="recovery-banner" role="status" data-help="You can keep browsing. Back up, move, restore and delete stay off until the unfinished action is undone.">
          <AlertTriangle size={16} />
          <strong>{interruptedDeletesOnly(recoveryState) ? "An earlier delete is waiting for your decision" : "An earlier action is waiting for your decision"}</strong>
          <span>{interruptedDeletesOnly(recoveryState) ? "Backup, move, restore and delete stay off until you check what was deleted." : recoveryState.operations.length === 1 ? "1 action didn't finish. Back up, move, restore and delete stay off until it's undone." : `${recoveryState.operations.length} actions didn't finish. Back up, move, restore and delete stay off until they're undone.`}</span>
          <button type="button" className="secondary-button compact" data-help="Show the unfinished action again and choose: undo it, or decide later. Undo never continues the old action." onClick={() => setRecoveryFrozen(false)}>
            Decide now
          </button>
        </div>
      ) : null}

      {standalone.session ? (
        <Suspense fallback={<section className="viewer-surface" aria-busy="true" aria-label="Viewer" />}>
          <StandaloneDocumentView
            viewer={standalone}
            mutationAvailable={mutationAvailable}
            requestConfirm={requestConfirm}
            setStatusText={setStatusText}
            onExit={() => void closeStandaloneViewer()}
            onOpenAnotherFile={() => void openFileInViewerPicker()}
            onAddFolderToProjects={(folder) => void addViewerFolderToProjects(folder, true)}
            onOpenInProject={(path) => enqueueOpenRequests([path])}
          />
        </Suspense>
      ) : null}

      {/* Hidden, not changed, while Viewer is open: closing Viewer returns to it exactly as it was. */}
      <WorkspaceGrid mode={isProjectLayout ? "project" : "tool"} style={standalone.session ? { ...workspaceStyle, display: "none" } : workspaceStyle} leftCollapsed={leftPaneCollapsedForLayout} rightCollapsed={rightPaneCollapsedForLayout} className={`${connectorBuild && aiExplainTarget && aiExplainDocked && !isProjectLayout ? "is-ai-edge-docked" : ""} ${reviewFocusedLayout ? "review-focused" : ""} ${primaryView === "settings" ? "workspace-settings" : ""}`}>
        <Sidebar collapsed={leftPaneCollapsedForLayout} onScrolledChange={setSidebarScrolled} panelResetKey={sidebarPanelKey} collapseButton={sidebarCollapseButton}>
          {!leftPaneCollapsedForLayout ? (
          <>
          <nav className="primary-nav" aria-label="Main navigation">
            <PrimaryNavButtons
              primaryView={primaryView} discoverView={discoverView}
              disabled={viewerActive}
              onOverview={showOverview}
              onDiscover={() => selectedProjectId === null ? showDiscover("organize") : showReview()}
              onRecovery={showRecovery}
              onSettings={openSettingsFromNavigation}
              settingsBadge={aiRequestsBadge}
              settingsHelp={SETTINGS_NAV_HELP}
            />
          </nav>

          {!shellViewer && !tourActive ? (
            <div className="sidebar-mode-switch" role="group" aria-label="Show projects or every folder">
              <button
                type="button"
                aria-pressed={sidebarMode === "projects"}
                onClick={() => setSidebarMode("projects")}
                data-help="Show the projects you've added in the sidebar."
              >
                <PanelLeft size={14} aria-hidden="true" />
                Project list
              </button>
              <button
                type="button"
                aria-pressed={sidebarMode === "explorer"}
                onClick={() => setSidebarMode("explorer")}
                data-help="Every folder on this PC's drives, biggest first, with your projects in color. Only names, sizes and dates are read."
              >
                <HardDrive size={14} aria-hidden="true" />
                Explorer
              </button>
            </div>
          ) : null}

          {sidebarMode === "explorer" && !shellViewer && !tourActive ? (
            <Suspense fallback={<section className="pane-section" aria-busy="true" aria-label="Explorer" />}>
              <ExplorerView
                looksLikePaths={explorerLooksLikePaths}
                measureSignal={explorerMeasureSignal}
                projectsKey={explorerProjectsKey}
                onOpenProject={(projectId) => {
                  setSidebarMode("projects");
                  selectProject(projectId);
                }}
                onAddProject={(path) => void addViewerFolderToProjects(path)}
                onSearchFolder={(path) => void chooseDeepDiscoveryRoot(path)}
                onReviewFolder={(path) => void runInvestigate(path)}
                onCopyPath={copyRowPath}
                showRowMenu={showRowMenu}
                setStatusText={setStatusText}
              />
            </Suspense>
          ) : (
          <section className="pane-section" data-tour="tour-projects">
            <div className="sidebar-section-heading-row">
              <button
                className="section-title section-toggle"
                type="button"
                aria-expanded={tourActive || !sidebarCollapsed.projects}
                data-help="Show or hide the list of projects you've added to Code Hangar."
                onClick={() => setSidebarCollapsed((current) => ({ ...current, projects: !current.projects }))}
              >
                {sidebarCollapsed.projects && !tourActive ? <ChevronRight size={15} /> : <ChevronDown size={15} />}
                <PanelLeft size={15} />
                <span>Projects</span>
                <small>{projectListCountLabel}</small>
              </button>
              {!shellViewer ? (
                <button
                  className="icon-button sidebar-refresh-projects"
                  type="button"
                  disabled={projectRefreshBusy || projectDiscoveryLoading}
                  aria-label="Refresh projects"
                  data-help="Follows projects you moved on the same drive and looks for new ones in your AI apps. Projects it can't find are marked, never removed."
                  onClick={() => void refreshProjects()}
                >
                  <RefreshCcw size={14} className={projectRefreshBusy ? "spin" : undefined} aria-hidden="true" />
                </button>
              ) : null}
              <Suspense fallback={null}><ConceptHelp concept="projects" /></Suspense>
            </div>
            {tourActive || !sidebarCollapsed.projects ? (
              <div className="project-list">
                {displayedProjects.length > 0 ? (
                  <div className="project-list-toolbar" role="group" aria-label="Find and filter projects">
                    <div className="project-search" data-help="Filter your projects by name, folder or AI app. To search the text of project docs, use Search inside files.">
                      <Search size={14} aria-hidden="true" />
                      <input
                        ref={projectSearchInputRef}
                        className="project-search-input"
                        type="search"
                        value={projectQuery}
                        onChange={(event) => setProjectQuery(event.target.value)}
                        onKeyDown={handleProjectSearchKeyDown}
                        placeholder="Filter projects…"
                        aria-label="Filter projects by name, folder or AI app"
                        aria-describedby="project-search-scope"
                      />
                      {projectQuery ? (
                        <button
                          className="project-search-clear"
                          type="button"
                          onClick={() => setProjectQuery("")}
                          aria-label="Clear the project filter"
                          data-help="Clear the filter text and show every project again."
                        >
                          <X size={13} />
                        </button>
                      ) : null}
                    </div>
                    <small
                      id="project-search-scope"
                      className={projectQuery || advancedMode ? "project-search-scope" : "visually-hidden"}
                    >
                      Searches names, folders and apps. For words inside files, use Search inside files.
                    </small>
                    {advancedMode ? <div className="list-controls" role="group" aria-label="Sort and filter projects">
                      <select
                        className="list-control"
                        value={projectSort}
                        onChange={(event) => setProjectSort(event.target.value as ProjectSort)}
                        aria-label="Sort projects"
                        data-help="Sort projects by name, by how many project docs they have, or by their most recent AI conversation."
                      >
                        <option value="name">Name A–Z</option>
                        <option value="size">Most project docs</option>
                        <option value="recent">Recently active</option>
                      </select>
                      <select
                        className="list-control"
                        value={effectiveProjectAppFilter}
                        onChange={(event) => setProjectAppFilter(event.target.value)}
                        aria-label="Filter projects by app"
                        data-help="Show only the projects used with one AI app."
                      >
                        <option value="all">All apps</option>
                        {projectAppOptions.map((option) => (
                          <option key={option.slug} value={option.slug}>{option.label}</option>
                        ))}
                      </select>
                      <select
                        className="list-control"
                        value={projectStatusFilter}
                        onChange={(event) => {
                          const chosen = event.target.value as ProjectStatusFilter;
                          savedProjectStatusFilterRef.current = chosen;
                          setProjectStatusFilter(chosen);
                        }}
                        aria-label="Filter projects by status"
                        data-help="Show only projects that are up to date, being scanned now, or out of date or missing (changed since the last scan, not fully scanned, or folder not found)."
                      >
                        <option value="all">Any status</option>
                        <option value="ready">Up to date</option>
                        <option value="scanning">Scanning</option>
                        <option value="needs-scan">Out of date or missing</option>
                      </select>
                    </div> : null}
                    {projectListFiltersActive || projectListHasOverflow ? <div className="project-filter-summary" aria-live="polite">
                      <span>{projectSidebarSummaryLabel({
                        matchCount: orderedDisplayedProjects.all.length,
                        totalCount: displayedProjects.length,
                        collapsed: projectListHasOverflow && !projectListExpanded,
                        hiddenCount: displayedSidebarProjects.hiddenCount,
                        statusFilter: projectStatusFilter
                      })}</span>
                      {projectListHasOverflow && !projectListExpanded ? (
                        <button
                          type="button"
                          onClick={() => setProjectListExpanded(true)}
                          data-help="Show every project in the list. You can show fewer again at any time."
                        >
                          Show all
                        </button>
                      ) : null}
                      {projectListFiltersActive ? (
                        <button
                          type="button"
                          onClick={clearProjectListFilters}
                          data-help="Clear the filter text and filters. Your projects don't change."
                        >
                          Clear
                        </button>
                      ) : null}
                    </div> : null}
                  </div>
                ) : null}
                {projectsFromCache ? (
                  <p className="context-list-note cached-project-note" data-help="This is your list from the last time Code Hangar ran. Sizes and scan states update by themselves once your list is open.">
                    Showing your projects from last time while Code Hangar opens your list.
                  </p>
                ) : null}
                {displayedProjects.length === 0 ? (
                  <div className="project-list-empty">
                    <p>{onlyExampleProjects(projects) ? "The example projects are hidden, and none of your own are added yet. Find the projects your AI tools worked on." : "No projects to show yet. Find the projects your AI tools worked on."}</p>
                    <button type="button" onClick={() => showDiscover("projects")} data-help="Open Find projects to look for the projects and AI conversations your AI apps keep on this PC.">
                      <FolderOpen size={14} />
                      Find projects
                    </button>
                  </div>
                ) : null}
                {displayedProjects.length > 0 && orderedDisplayedProjects.all.length === 0 ? (
                  <div className="project-list-empty">
                    <p>No projects match these filters. To search the text of project docs, use Search inside files.</p>
                    <button type="button" onClick={clearProjectListFilters} data-help="Clear the filter text and filters. Your projects don't change.">
                      <X size={14} />
                      Clear filters
                    </button>
                  </div>
                ) : null}
                {projectListHasOverflow && projectListExpanded ? (
                  <button
                    type="button"
                    className="project-list-more"
                    onClick={() => setProjectListExpanded(false)}
                    data-help={`Show only the first ${PROJECT_LIST_PREVIEW_LIMIT} projects again, so AI conversations, Pinned and Recent stay close.`}
                  >
                    Show fewer
                  </button>
                ) : null}
                {displayedSidebarProjects.projects.map((project) => {
                  const isFirstArchived = firstRenderedArchivedProjectId === project.id;
                  const isArchived = archivedProjectIds.has(project.id);
                  const isSelectedProject = project.id === selectedProjectId;
                  const keepSelectedArchivedVisible = isArchived && archivedCollapsed && isSelectedProject;
                  const state = projectScanState(project);
                  const watch = projectWatchStatus(project);
                  const watchBadge = watch && watch.state !== "clean" && watch.state !== "disabled" ? watch.state : null;
                  const sidebarPath = projectRootPath(project);
                  const pathShown = showAllProjectPaths;
                  const renderProjectRow = shouldRenderProjectRow({
                    isArchived,
                    archivedCollapsed,
                    isSelected: isSelectedProject
                  });
                  return (
                    <Fragment key={project.id}>
                    {isFirstArchived ? (
                      <button
                        type="button"
                        className="project-archived-divider"
                        aria-expanded={!archivedCollapsed}
                        onClick={() => setArchivedCollapsed((current) => !current)}
                        data-help="None of your AI conversations point to these projects yet. That's common for new projects. It doesn't mean they're old or safe to delete. Click to show or hide them."
                      >
                        {archivedCollapsed ? <ChevronRight size={12} /> : <ChevronDown size={12} />}
                        <Archive size={12} /> No AI conversations yet <small>{orderedDisplayedProjects.archived.length}</small>
                      </button>
                    ) : null}
                    {renderProjectRow ? (
                      <ProjectRow
                        project={project}
                        state={state}
                        watchBadge={watchBadge}
                        watchReason={watch ? watch.reason : ""}
                        isSelected={isSelectedProject}
                        keepSelectedArchivedVisible={keepSelectedArchivedVisible}
                        showPath={pathShown}
                        sidebarPath={sidebarPath}
                        onSelect={rowSelectProject}
                        onContextMenu={shellViewer ? undefined : rowShowProjectMenu}
                        location={markedOrNull(projectLocations[project.id])}
                      />
                    ) : null}
                    </Fragment>
                  );
                })}
                {projectListHasOverflow && !projectListExpanded ? (
                  <button
                    type="button"
                    className="project-list-more"
                    onClick={() => setProjectListExpanded(true)}
                    data-help="Show every project in the list. To jump straight to one, type in the filter box or press Ctrl+P."
                  >
                    Show all ({displayedSidebarProjects.hiddenCount} more)
                  </button>
                ) : null}
              </div>
            ) : null}
          </section>
          )}

          {(sidebarMode === "projects" || shellViewer || tourActive) && (sessionInventory.length > 0 || advancedMode || realProjectCount > 0) ? <section className="pane-section">
            <div className="sidebar-section-heading-row">
              <button
                className="section-title section-toggle"
                type="button"
                aria-expanded={!sidebarCollapsed.sessions}
                data-help={sessionListHeadingHelp(sessionInventoryState, sessionListMayMiss)}
                onClick={() => setSidebarCollapsed((current) => ({ ...current, sessions: !current.sessions }))}
              >
                {sidebarCollapsed.sessions ? <ChevronRight size={15} /> : <ChevronDown size={15} />}
                <MessageSquare size={15} />
                <span>AI conversations</span>
                <small>{sessionListCountLabel}</small>
              </button>
              <button
                type="button"
                className="icon-button section-refresh"
                onClick={() => void runProjectDiscovery(500, "sessions")}
                disabled={projectDiscoveryLoading || sessionInventoryRefreshing}
                aria-label="Refresh AI conversations"
                data-help="Look again for conversations your AI apps saved on this PC. Nothing is sent anywhere, and nothing changes."
              >
                <RefreshCcw size={13} className={sessionInventoryRefreshing ? "spin" : undefined} />
              </button>
              <Suspense fallback={null}><ConceptHelp concept="sessions" /></Suspense>
            </div>
            {!sidebarCollapsed.sessions ? (
              sessionInventory.length === 0 ? (
                <div className="context-list">
                  <div className="project-list-empty">
                    <p>{sessionInventoryRefreshing ? "Loading your AI conversations…" : "No AI conversations found yet."}</p>
                    <button type="button" disabled={projectDiscoveryLoading || sessionInventoryRefreshing} onClick={() => void runProjectDiscovery(500, "sessions")} data-help="Looks for conversations your AI apps saved on this PC, including agent chats and ones without a project, and groups them under your projects.">
                      <Search size={14} />
                      Find AI conversations
                    </button>
                  </div>
                </div>
              ) : (
                <>
                  {sessionInventory.length > 1 ? (
                    <div className="project-list-toolbar session-list-toolbar" role="group" aria-label="Find and filter AI conversations">
                      <div className="project-search session-search" data-help="Filter conversations by title, folder, project or AI app. Matching groups open while you type.">
                        <Search size={14} aria-hidden="true" />
                        <input
                          className="project-search-input"
                          type="search"
                          value={sessionQuery}
                          onChange={(event) => setSessionQuery(event.target.value)}
                          placeholder="Find a conversation…"
                          aria-label="Find a conversation"
                        />
                        {sessionQuery ? (
                          <button
                            className="project-search-clear"
                            type="button"
                            onClick={() => setSessionQuery("")}
                            aria-label="Clear conversation search"
                            data-help="Clear the conversation search text."
                          >
                            <X size={13} />
                          </button>
                          ) : null}
                      </div>
                      <div className="session-scope-control" role="group" aria-label="Which conversations to show">
                        <button
                          className={`segmented session-scope-button ${sessionScope === "all" ? "active" : ""}`}
                          type="button"
                          aria-pressed={sessionScope === "all"}
                          onClick={() => setSessionScope("all")}
                          data-help="Show every AI conversation Code Hangar found."
                        >
                          All
                        </button>
                        <button
                          className={`segmented session-scope-button ${sessionScope === "independent" ? "active" : ""}`}
                          type="button"
                          aria-pressed={sessionScope === "independent"}
                          onClick={() => setSessionScope("independent")}
                          data-help="Show only conversations that aren't linked to a project you added."
                        >
                          Without a project
                        </button>
                        <button
                          className={`segmented session-scope-button ${sessionScope === "projects" ? "active" : ""}`}
                          type="button"
                          aria-pressed={sessionScope === "projects"}
                          onClick={() => setSessionScope("projects")}
                          data-help="Show only conversations linked to a project you added."
                        >
                          Projects
                        </button>
                      </div>
                      {advancedMode ? <div className="list-controls" role="group" aria-label="Sort and filter AI conversations">
                        <select
                          className="list-control"
                          value={sessionSort}
                          onChange={(event) => setSessionSort(event.target.value as SessionSort)}
                          aria-label="Sort conversations"
                          data-help="Order conversations by most recent or by name."
                        >
                          <option value="recent">Most recent</option>
                          <option value="name">Name A–Z</option>
                        </select>
                        <select
                          className="list-control"
                          value={effectiveSessionAppFilter}
                          onChange={(event) => setSessionAppFilter(event.target.value)}
                          aria-label="Filter conversations by app"
                          data-help="Show only conversations from one AI app."
                        >
                          <option value="all">All apps</option>
                          {sessionAppOptions.map((option) => (
                            <option key={option.slug} value={option.slug}>{option.label}</option>
                          ))}
                        </select>
                      </div> : null}
                      <div className="project-filter-summary session-filter-summary" aria-live="polite">
                        <span>Showing {displayedSessionGroups.count} of {sessionInventory.length}</span>
                        {sessionListFiltersActive ? (
                          <button
                            type="button"
                            onClick={clearSessionListFilters}
                            data-help="Show every conversation again: clears the search, the app filter and the choice above."
                          >
                            Clear
                          </button>
                        ) : null}
                      </div>
                    </div>
                  ) : null}
                  {displayedSessionGroups.count === 0 ? (
                    <div className="project-list-empty session-filter-empty">
                      <p>No conversations match these filters.</p>
                      <button type="button" onClick={clearSessionListFilters} data-help="Show every conversation again: clears the search, the app filter and the choice above.">
                        <X size={14} />
                        Clear filters
                      </button>
                    </div>
                  ) : (
                    <div className="session-sidebar-groups">
                      {renderedSessionGroups.independent.length > 0 ? (
                        <SidebarSessionGroup
                          title="Without a project"
                          kind="independent"
                          sessions={renderedSessionGroups.independent}
                          defaultCollapsed={false}
                          previewLimit={SIDEBAR_INDEPENDENT_SESSION_ITEM_LIMIT}
                          openSession={rowOpenSession}
                          showSessionMenu={showSessionMenu}
                          forceExpanded={sessionSearchActive}
                        />
                      ) : null}
                      {renderedSessionGroups.projectGroups.length > 0 ? (
                        <div className="session-sidebar-section project-sessions">
                          <div className="session-sidebar-section-title">
                            <Folder size={12} aria-hidden="true" />
                            <span>By project</span>
                            <small>{displayedSessionGroups.projectGroups.length}</small>
                          </div>
                          {sessionGroupsExpanded && !sessionContentFiltersActive ? (
                            <button
                              type="button"
                              className="project-list-more session-list-more"
                              onClick={() => setSessionGroupsExpanded(false)}
                              data-help={`Collapse the project section back to the ${SESSION_GROUP_PREVIEW_LIMIT} most recent groups.`}
                            >
                              Show fewer project groups
                            </button>
                          ) : null}
                          {renderedSessionGroups.projectGroups.map((group) => (
                            <SidebarSessionGroup
                              key={`project-${group.project.id}`}
                              title={group.project.name}
                              kind="project"
                              sessions={group.sessions}
                              openSession={rowOpenSession}
                              showSessionMenu={showSessionMenu}
                              projectId={group.project.id}
                              onOpenProject={rowSelectProject}
                              forceExpanded={sessionSearchActive}
                            />
                          ))}
                          {renderedSessionGroups.compacted ? (
                            <button
                              type="button"
                              className="project-list-more session-list-more"
                              onClick={() => setSessionGroupsExpanded(true)}
                              data-help="Show the conversations of every project. Tip: use Find a conversation to jump straight to one."
                            >
                              Show all project groups ({renderedSessionGroups.hiddenGroupCount} more)
                            </button>
                          ) : null}
                        </div>
                      ) : null}
                      {renderedSessionGroups.hermes.length > 0 ? (
                        <div className="session-sidebar-section autonomous-sessions">
                          <SidebarSessionGroup title={agentChatsGroupTitle(renderedSessionGroups.hermes)} kind="hermes" sessions={renderedSessionGroups.hermes} defaultCollapsed openSession={rowOpenSession} showSessionMenu={showSessionMenu} forceExpanded={sessionSearchActive} />
                        </div>
                      ) : null}
                    </div>
                  )}
                </>
              )
            ) : null}
          </section> : null}

          {displayedPinnedItems.length > 0 ? (
            <section className="pane-section compact">
              <button
                className="section-title section-toggle"
                type="button"
                aria-expanded={!sidebarCollapsed.pinned}
                data-help="Show or hide pinned projects and files."
                onClick={() => setSidebarCollapsed((current) => ({ ...current, pinned: !current.pinned }))}
              >
                {sidebarCollapsed.pinned ? <ChevronRight size={15} /> : <ChevronDown size={15} />}
                <Pin size={15} />
                <span>Pinned</span>
                <small>{displayedPinnedItems.length}</small>
              </button>
              {!sidebarCollapsed.pinned ? (
                <>
                  {displayedPinnedItems.slice(0, 8).map((item) => {
                    const pinnedProject = item.itemKind === "project"
                      ? projects.find((project) => project.id === item.nodeId) ?? null
                      : null;
                    return (
                      <button
                        className="small-row"
                        key={`${item.itemKind}-${item.projectId ?? "none"}-${item.nodeId}`}
                        type="button"
                        data-help={`Open pinned ${item.itemKind} ${item.path}. Right-click for more actions.`}
                        onClick={() => pinnedProject ? selectProject(pinnedProject.id) : void openNode(item.nodeId, { projectId: item.projectId })}
                        onContextMenu={(event) => pinnedProject
                          ? showProjectMenu(pinnedProject, event)
                          : showFileMenu({ nodeId: item.nodeId, projectId: item.projectId, path: item.path, label: item.path }, event)}
                      >
                        {pinnedProject?.name ?? item.path}
                      </button>
                    );
                  })}
                </>
              ) : null}
            </section>
          ) : null}

          {displayedRecentItems.length > 0 ? <section className="pane-section compact">
            <button
              className="section-title section-toggle"
              type="button"
              aria-expanded={!sidebarCollapsed.recent}
              data-help="Show or hide recently opened files. Opening from here keeps the current order."
              onClick={() => setSidebarCollapsed((current) => ({ ...current, recent: !current.recent }))}
            >
              {sidebarCollapsed.recent ? <ChevronRight size={15} /> : <ChevronDown size={15} />}
              <History size={15} />
              <span>Recent</span>
              <small>{displayedRecentItems.length}</small>
            </button>
            {!sidebarCollapsed.recent ? (
              <>
                {displayedRecentItems.length === 0 ? <p className="muted">No recent files in this view.</p> : null}
                {displayedRecentItems.slice(0, recentShowAll ? displayedRecentItems.length : 5).map((item) => (
                  <button
                    className="small-row"
                    key={`${item.projectId ?? "none"}-${item.nodeId}-${item.openedAt}`}
                    type="button"
                    data-help={`Open recent file ${item.path} without moving it to the top. Right-click for more actions.`}
                    onClick={() => openNode(item.nodeId, { recordRecent: false, projectId: item.projectId })}
                    onContextMenu={(event) => showFileMenu({ nodeId: item.nodeId, projectId: item.projectId, path: item.path, label: item.path }, event)}
                  >
                    {item.path}
                  </button>
                ))}
                {displayedRecentItems.length > 5 ? (
                  <button
                    type="button"
                    className="session-group-more"
                    onClick={() => setRecentShowAll((value) => !value)}
                    data-help={recentShowAll ? "Return to the 5 most recently opened files." : "Show every recently opened file Code Hangar is tracking."}
                  >
                    {recentShowAll ? "Show top 5" : `Show all recent files (${displayedRecentItems.length})`}
                  </button>
                ) : null}
              </>
            ) : null}
          </section> : null}
          </>
          ) : null}
        </Sidebar>

        <div
          className={`pane-resizer left-resizer ${leftPaneCollapsedForLayout ? "collapsed-resizer" : ""}`}
          role="separator"
          aria-label="Resize the sidebar"
          aria-orientation="vertical"
          data-help={leftPaneCollapsedForLayout ? "The sidebar is hidden. Show it first to change its width." : "Drag to make the sidebar wider or narrower."}
          onMouseDown={leftPaneCollapsedForLayout ? undefined : startPaneResize("left")}
        />

        {isProjectLayout ? (
          <>
        <ProjectWorkspace panelResetKey={centerPanelKey}>
          {primaryView === "review" ? (
            <div className="project-review-workspace">
              <JourneyNavigation primaryView={primaryView} discoverView={discoverView} hasProject={Boolean(selectedProject)} onOverview={showOverview} onDiscover={showDiscover} onReview={showReview} onUnavailable={setStatusText} />
              {selectedProject ? (
                <button type="button" className="tool-back-button" onClick={() => showProjectWorkspace("context")} data-help="Go back to this project's tabs: Project docs, What changed, Files, Disk space, File links and AI conversations.">
                  <ArrowLeft size={15} />
                  Back to {selectedProject.name}
                </button>
              ) : (
                <button type="button" className="tool-back-button" onClick={() => showOverview()} data-help="Go back to Projects, the list of projects you added. Nothing changes.">
                  <ArrowLeft size={15} />
                  Back to Projects
                </button>
              )}
              <Suspense fallback={<ToolViewFallback />}>
              <ReviewImpactView
                temporaryLook={Boolean(investigation && activeOperationPlan && (explorerPathKey(activeOperationPlan.target.path) === explorerPathKey(investigation.path) || explorerPathKey(activeOperationPlan.target.path).startsWith(`${explorerPathKey(investigation.path)}\\`)))}
                planTargetNode={planTargetNode}
                setPlanTargetNode={setPlanTargetNode}
                selectedProject={selectedProject}
                selectedProjectId={selectedProjectId}
                preview={preview}
                openFolder={folderExplanation?.nodeId ? { nodeId: folderExplanation.nodeId, label: folderExplanation.displayName, projectId: folderExplanation.projectId } : null}
                planJobId={planJobId}
                planJobStatus={planJobStatus}
                planLoading={planLoading}
                planFailure={planFailure}
                onRescanAllFolders={shellViewer ? undefined : () => void rescanAllRoots()}
                onOpenProjectFolders={shellViewer ? undefined : () => showSettings("folders")}
                operationPlan={activeOperationPlan}
                setOperationPlan={setOperationPlan}
                riskReport={activeRiskReport}
                setRiskReport={setRiskReport}
                reportLoading={reportLoading}
                reportError={reportError}
                advancedMode={advancedMode}
                mutationAvailable={mutationAvailable}
                mutationBackupLevel={mutationBackupLevel}
                mutationBackupId={mutationBackupId}
                setMutationBackupLevel={setMutationBackupLevel}
                mutationAllowSameVolume={mutationAllowSameVolume}
                mutationIncludeProtected={mutationIncludeProtected}
                setMutationAllowSameVolume={setMutationAllowSameVolume}
                mutationBusy={mutationBusy}
                mutationMessage={mutationMessage}
                mutationProgress={mutationProgress}
                cancelMutation={cancelMutation}
                lastMutationMove={lastMutationMove?.targetNodeId === reviewTargetNodeId ? lastMutationMove : null}
                lastMutationStep={lastMutationStep}
                setPlanJobId={setPlanJobId}
                setPlanJobStatus={setPlanJobStatus}
                setPlanLoading={setPlanLoading}
                setStatusText={setStatusText}
                buildPreviewPlan={buildPreviewPlan}
                cancelPreviewPlan={cancelPreviewPlan}
                exportRiskReport={exportRiskReport}
                runMutationBackup={runMutationBackup}
                unlinkOutdatedBackup={() => setMutationBackupId(null)}
                runMutationMove={runMutationMove}
                selectProject={selectProject}
                showDiscover={showDiscover}
                showRecovery={showRecovery}
                projectNameFor={(projectId) => displayedProjects.find((project) => project.id === projectId)?.name}
                cleanElsewhere={(file) => {
                  // A delete never reaches outside the folder checked: the file is cleaned
                  // from its own project, with Review & clean opened there on it.
                  selectProject(file.projectId);
                  setPlanTargetNode({ nodeId: file.nodeId, label: file.displayName, kind: "file" });
                  showReview();
                  void buildPreviewPlan(file.nodeId);
                }}
                setOrphanScope={setOrphanScope}
                setOrphanMode={setOrphanMode}
                setOrphanAutoRunSeq={setOrphanAutoRunSeq}
                pendingRemoval={pendingRemovalNotice}
                removalResult={removalResult}
                removalFinishing={removalFinishing}
                onCancelRemoval={() => {
                  const pending = pendingPostMoveUnregister.current;
                  pendingPostMoveUnregister.current = null;
                  disarmDeleteAfterCheck();
                  setPendingRemovalNotice(null);
                  setStatusText(pending
                    ? `Stopped removing ${pending.project.name} from its lists. It stays in your AI apps and in Code Hangar. Nothing changed.`
                    : "Nothing is waiting to be removed.");
                }}
                onFinishRemoval={() => void finishProjectRemoval()}
                onDismissRemovalResult={() => setRemovalResult(null)}
                onOpenDelete={mutationAvailable ? () => { reviewDelete.open(); } : undefined}
                recoveryPending={Boolean(recoveryState?.pending)}
                lastReviewDelete={reviewDelete.lastRun}
                onOpenBackupFolder={(backupId) => {
                  api.mutationBackupFolderReveal(backupId).catch((error) => setStatusText(backendErrorLine(error, "open the backup folder")));
                }}
                onOpenRecycleBin={() => {
                  api.mutationRecycleBinOpen().catch((error) => setStatusText(backendErrorLine(error, "open the Recycle Bin")));
                }}
                onRemoveMissingProject={selectedProject && activeOperationPlan?.target.kind === "project" ? () => {
                  const project = selectedProject;
                  const root = roots.find((candidate) => candidate.id === project.scanRootId)
                    ?? roots.find((candidate) => normalizeProjectRootPath(candidate.path) === normalizeProjectRootPath(project.path));
                  if (root) void unregisterRoot(root.id);
                  else void removeOrphanProject(project);
                } : undefined}
                onDismissDeleteResult={reviewDelete.dismissResult}
              />
              </Suspense>
            </div>
          ) : previewSession ? (
            <Suspense fallback={<ToolViewFallback />}>
            <SessionCenterView
              session={previewSession}
              preview={sessionPreview}
              loading={sessionPreviewLoading}
              loadKind={sessionPreviewLoadKind}
              error={sessionPreviewError}
              onLoadMore={loadMoreSessionPreview}
              onLoadFull={loadFullSessionPreview}
              findWords={sessionFind?.path === previewSession.path ? sessionFind.words : null}
              onCloseFind={() => { sessionFindRef.current = null; setSessionFind(null); }}
              onBack={() => {
                // Prefer the actual origin screen (for example a filtered project
                // session list). With no history, fall back to the linked project.
                if (viewBackStack.length > 0) {
                  void goBack();
                } else if (previewSessionProject) {
                  selectProject(previewSessionProject.id);
                } else {
                  invalidateShellOpenIntent();
                  setPreviewSession(null);
                }
              }}
              backLabel={previewSessionProject?.name ?? null}
              onOpenChanges={previewSessionProject && !isHermesSessionKind(previewSession.sessionKind) ? () => {
                // Open What changed of the linked project with this conversation selected.
                requestRecapConversation(previewSessionProject.id, recapConversationKey(previewSession));
                openProjectRecap(previewSessionProject.id);
              } : undefined}
            />
            </Suspense>
          ) : (
          <ProjectFlowContext.Provider value={projectFlowActions}>
          <TreeMoveMarksContext.Provider value={treeMoveMarks}>
          <ProjectCenterView
            projectView={projectView}
            setProjectView={showProjectWorkspace}
            selectedProject={selectedProject}
            selectedProjectId={selectedProjectId}
            cliShortcutAvailable={mutationAvailable}
            cliShortcut={cliShortcut}
            cliShortcutBusy={cliShortcutBusy}
            onOpenProjectCli={openProjectCliWithSystem}
            onManageCliTools={() => setCliToolsTarget(selectedProject)}
            preview={preview}
            folderExplanation={folderExplanation}
            previewMode={previewMode}
            setPreviewMode={setPreviewMode}
            editor={{
              available: mutationAvailable && nativeClose.ready
                && preview?.state === "ready"
                && preview.nodeId > 0
                && !preview.truncated
                && !preview.wasRevealed
                && textEncodingEditable(preview)
                && (preview.fileKind === "text" || preview.fileKind === "markdown"),
              // Why Edit text is off when the reason is one the person can wait for or read:
              // a file not yet in Code Hangar's list, or text that isn't UTF-8.
              pendingReason: mutationAvailable && preview?.state === "ready"
                && !preview.truncated && !preview.wasRevealed
                && (preview.fileKind === "text" || preview.fileKind === "markdown")
                ? preview.nodeId <= 0
                  ? projectEditPendingReason(selectedProjectScanRoot?.enabled === false)
                  : encodingEditReason((preview as { textEncoding?: string | null }).textEncoding)
                : null,
              draft: editDraft,
              baseline: activeDraft?.baseline ?? null,
              saving: editSaving || nativeClose.pending,
              dirty: activeDraft ? hasDraftChanges(activeDraft) : false,
              canUndo: !!editUndo && editUndo.nodeId === preview?.nodeId,
              onChange: setEditDraft,
              onSave: saveEditedFile,
              onRevert: revertEditedFile,
              onUndo: () => void undoEditedFile(),
              applyOnTopOfDisk: applyEditOnTopOfDisk
            }}
            togglePin={togglePin}
            selectedPinned={selectedPinned}
            tabs={tabs}
            draggedTabNodeId={draggedTabNodeId}
            tabDropTargetNodeId={tabDropTargetNodeId}
            showTabMenu={showTabMenu}
            suppressNextTabClickRef={suppressNextTabClickRef}
            openNode={(nodeId) => void openWorkspaceTab(nodeId)}
            openNodeInTree={(nodeId, projectId) => openNodeInTree(nodeId, { projectId })}
            startTabPointerDrag={startTabPointerDrag}
            closeTab={closeTab}
            loadStatus={projectWorkspace.loadStatus}
            loadError={projectWorkspace.error}
            loadProjectData={loadProjectData}
            contentGridStyle={contentGridStyle}
            rootTreeItems={rootTreeItems}
            expandedTree={expandedTree}
            treePages={treePages}
            treeLoading={treeLoading}
            toggleExpandedTree={toggleExpandedTree}
            loadTreeChildren={loadTreeChildren}
            continueSubtreeScan={continueSubtreeScan}
            explainFolder={explainFolder}
            showTreeMenu={showTreeMenu}
            showFileMenu={showFileMenu}
            showSessionMenu={showSessionMenu}
            zoneShowProtectedMetadata={zoneShowProtectedMetadata}
            startTreeResize={startTreeResize}
              contextFiles={contextFiles}
              projectOverlapWarning={selectedProjectOverlapWarning}
            selectedFootprint={selectedFootprintForView}
            projectScanState={projectScanState}
            projectStateLabel={projectStateLabel}
            canRescanProject={Boolean(selectedProjectScanRoot)}
            onRescanProject={() => {
              if (selectedProjectScanRoot) void startRootScan(selectedProjectScanRoot.id);
            }}
            onOpenScanFolders={() => showSettings("folders")}
            projectSessions={selectedProjectSessions}
            onOpenSession={openSession}
            onFindSessions={() => void runProjectDiscovery(500, "sessions")}
            relationships={relationships}
            relationshipsMembership={relationshipsMembership}
            relationshipsLoading={relationshipsLoading}
            graphMap={graphMap}
            graphMapLoading={graphMapLoading}
            graphMapError={graphMapError}
            graphMapExpansion={graphMapExpansion}
            onExpandGraphMap={() => void runGraphMapExpansion(true)}
            onPauseGraphMap={pauseGraphMapExpansion}
            onContinueGraphMap={() => void runGraphMapExpansion(false)}
            onRescanOutOfDate={shellViewer ? undefined : (rootIds) => void rescanOutOfDateFolders(rootIds)}
            scanningRootIds={scanningRootIds}
            revealPreview={revealPreview}
            zoneAllowSensitiveReveal={zoneAllowSensitiveReveal}
            openProtectedSettings={() => showSettings("protection")}
            setStatusText={setStatusText}
            onExplainSelection={showPreviewSelectionMenu}
            onFileMutated={async (nodeId) => {
              const projectId = preview?.nodeId === nodeId ? preview.projectId : selectedProjectId;
              if (!projectId) {
                setStatusText("This file’s project isn’t selected any more, so its view wasn’t refreshed.");
                return;
              }
              invalidatePreviewCache(nodeId);
              setEditUndo(null);
              await openNode(nodeId, {
                projectId,
                mode: previewMode,
                recordRecent: false,
                refreshOnly: true,
                replaceHistory: true,
                allowProjectSwitch: false
              });
              void refreshWrittenFile(projectId, nodeId);
            }}
            changesUnlocked={changesUnlocked}
            onRequestChangeAccess={(mode) => requestChangeAccess({ kind: "mode", mode })}
            onRelockChanges={() => {
              // Mention kept changes only when there are some.
              const kept = unsavedDrafts.some((draft) => draft.projectId === unlockedChangeProjectId)
                || valueDrafts.some((file) => file.projectId === unlockedChangeProjectId && file.draftCount > 0);
              setUnlockedChangeProjectId(null);
              setRewriteTarget(null);
              setStatusText(kept ? "Editing is off again for this project. Your unsaved changes are kept." : "Editing is off again for this project.");
            }}
            onOverview={showOverview}
            onAddProjects={() => setAddProjectsVisible(true)}
            connectorBuild={connectorBuild}
            recapDetailLayer={connectorBuild ? RecapAiLayer : undefined}
            onUndoAiSession={connectorBuild ? async (nodeId, sessionId) => (
              await undoRewriteSession(nodeId, sessionId, preview?.projectId)
            ) !== null : undefined}
            hiddenBehindViewer={standalone.session !== null}
          />
          </TreeMoveMarksContext.Provider>
          </ProjectFlowContext.Provider>
          )}
        </ProjectWorkspace>

        <div
          className={`pane-resizer right-resizer ${rightPaneCollapsedForLayout ? "collapsed-resizer" : ""}`}
          role="separator"
          aria-label="Resize the details pane"
          aria-orientation="vertical"
          data-help={rightPaneCollapsedForLayout ? "The details pane is hidden. Show it first to change its width." : "Drag to make the details pane wider or narrower."}
          onMouseDown={rightPaneCollapsedForLayout ? undefined : startPaneResize("right")}
        />
          </>
        ) : null}

        <RightWorkspace collapsed={rightPaneCollapsedForLayout} scrollResetKey={rightWorkspaceScrollKey} panelResetKey={rightPanelKey} collapseButton={isProjectLayout ? detailsCollapseButton : undefined}>
          {isProjectLayout ? (
            <>
            {!rightPaneCollapsedForLayout ? (
            <div className="details-pane-heading" data-help="Details about the file or folder you have open. The precise technical fields are further down.">
              <Info size={16} />
              <div>
                <strong>Details</strong>
                <span>{detailsPaneSubject}</span>
              </div>
            </div>
            ) : null}
            </>
          ) : (
            <header className="tool-workspace-header">
              <div className="tool-workspace-copy">
                <span>{workspaceEyebrow(primaryView, discoverView)}</span>
                <div className="heading-with-help">
                  <h1>{workspaceTitle(primaryView, discoverView, settingsView)}</h1>
                  <WorkspaceConceptHelp view={primaryView} discoverView={discoverView} settingsView={settingsView} />
                </div>
                <p>{workspaceDescription(primaryView, discoverView, settingsView, fileActions)}</p>
              </div>
              {(primaryView === "discover" || primaryView === "overview") ? (
                <JourneyNavigation primaryView={primaryView} discoverView={discoverView} hasProject={Boolean(selectedProject)} onOverview={showOverview} onDiscover={showDiscover} onReview={showReview} onUnavailable={setStatusText} />
              ) : null}
              {primaryView === "settings" ? (
                <nav className="tool-subnav" aria-label="Settings sections">
                  <button className={settingsView === "appearance" ? "active" : ""} type="button" onClick={() => showSettings("appearance")} data-help="Text size, theme, layout and what Code Hangar shows when it starts.">
                    <SlidersHorizontal size={15} /> Appearance &amp; startup
                  </button>
                  <button data-tour="tour-learning-center-nav" className={settingsView === "learning" ? "active" : ""} type="button" onClick={() => showSettings("learning")} data-help="Step-by-step guides for every main task, and the welcome tour. Guides only explain; they change nothing.">
                    <BookOpen size={15} /> Help & tutorials
                  </button>
                  <button className={settingsView === "folders" ? "active" : ""} type="button" onClick={() => showSettings("folders")} data-help="See, pause and re-scan the folders you added. Removing one from Code Hangar never touches its files.">
                    <Database size={15} /> Project folders
                  </button>
                  <button className={settingsView === "protection" ? "active" : ""} type="button" onClick={() => showSettings("protection")} data-help="See which files keep their contents hidden, and whether you can show them until you close Code Hangar.">
                    <Shield size={15} /> Protected files
                  </button>
                  {connectorFrontendBuild ? <button data-tour="tour-connector-settings" className={settingsView === "connector" ? "active" : ""} type="button" onClick={() => showSettings("connector")} data-help={aiAssistanceDescription}>
                    <Plug size={15} /> AI assistance
                  </button> : null}
                  <button className={settingsView === "advanced" ? "active" : ""} type="button" onClick={() => showSettings("advanced")} data-help="Your version, how hard Code Hangar works your PC, and a support file. No safety rule changes here.">
                    <Settings size={15} /> System
                  </button>
                </nav>
              ) : null}
            </header>
          )}

          <Suspense fallback={<ToolViewFallback />}>
          {primaryView === "settings" && settingsView === "models" ? (
            <section className="settings-card settings-moved-card">
              <h3>This setting has moved</h3>
              <p>{connectorFrontendBuild ? "AI settings are now under AI assistance." : "Your settings are now under System."}</p>
              <button type="button" onClick={() => showSettings(connectorFrontendBuild ? "connector" : "advanced")} data-help="Opens the page where these settings are now.">
                {connectorFrontendBuild ? "Open AI assistance" : "Open System"}
              </button>
            </section>
          ) : null}
          {primaryView === "settings" && settingsView === "advanced" ? (
            <SettingsSystemView
              security={security}
              mutationAvailable={mutationAvailable}
              mutationCapabilityCheck={mutationCapabilityCheck}
              advancedMode={advancedMode}
              shellIntegration={shellIntegration}
              shellIntegrationBusy={shellIntegrationBusy}
              shellIntegrationError={shellIntegrationError}
              updateShellIntegration={updateShellIntegration}
              updateBackgroundStartup={updateBackgroundStartup}
              openWindowsDefaultApps={openWindowsDefaultApps}
              refreshProjectsInBackground={refreshProjectsInBackground}
              resourceProfile={resourceProfile}
              resourceProfileLoading={resourceProfileLoading}
              resourceProfileError={resourceProfileError}
              loadSystemResourceProfile={loadSystemResourceProfile}
              performanceMode={performanceMode}
              choosePerformanceMode={choosePerformanceMode}
            />
          ) : null}
          {primaryView === "settings" && settingsView === "connector" && connectorFrontendBuild ? (
            <>
            <section className="pane-section compact settings-connector-introduction">
              <div className="settings-connector-intro">
                <h3>Optional AI features</h3>
                <ul className="settings-connector-entries">
                  <li><strong><Term help="The AI you set up for Explain with AI: a local AI model on your PC, an online AI service with your API key, or a subscription sign-in where the service allows it. Second opinion can ask it too.">General AI</Term></strong> explains files and code you select. <button type="button" className="secondary-button" onClick={() => openLearningDestination({ kind: "settings", view: "connector", section: "provider" })}>Set up General AI</button></li>
                  <li><strong><Term help="Advice before you remove files. You see what will be sent and confirm every file action yourself.">Second opinion</Term></strong> gives advice before you remove files: an AI reads what Code Hangar found and answers Yes, No or &ldquo;Check this yourself&rdquo;. It&apos;s off until you choose <Term help="An AI service that answers Yes, No or Check this yourself about removing files and says how sure it is.">Jev</Term> or General AI. <button type="button" className="secondary-button" onClick={() => openLearningDestination({ kind: "settings", view: "connector", section: "second-opinion" })}>Set up Second opinion</button></li>
                  <li><strong><Term help="AI apps on this PC, like Claude or Cursor, that you allow to ask Code Hangar about the projects you choose. They read those projects as Code Hangar shows them; private files stay hidden unless you say yes.">Connected AI apps</Term></strong> such as Claude or Cursor can ask Code Hangar about projects you choose. <button type="button" className="secondary-button" onClick={() => openLearningDestination({ kind: "settings", view: "connector", section: "connected-apps" })}>Manage app access</button></li>
                </ul>
                <p className="settings-connector-boundary">AI never cleans up on its own: every backup, move and delete waits for your confirmation in Review &amp; clean.</p>
              </div>
            </section>
            <section className="pane-section compact settings-connector-groups" aria-labelledby="general-ai-heading" onFocusCapture={() => setAiSettingsSection("provider")}>
            <h3 id="general-ai-heading">General AI</h3>
            <details ref={learningSectionRefs.provider} id="learning-provider" className="settings-disclosure">
              <summary data-help="Set up where Explain with AI gets its answers. This doesn't let AI clean up files or give connected apps any permissions.">
                <span><strong>Set up Explain with AI</strong><small>Choose a local AI model on your PC, an online AI service with your API key, or a subscription sign-in where the service allows it.</small></span>
              </summary>
              <div className="settings-disclosure-body settings-connector-body">
                <div className="settings-guide-callout" data-help="A step-by-step guide to choosing where answers come from, seeing what is sent and what stays private. Reading it changes nothing.">
                  <div><strong>Want a guide first?</strong><span>Take the step-by-step guide before you choose.</span></div>
                  <button type="button" className="secondary-button" onClick={() => setLearningTutorialId("ai-explain")} data-help="Opens the Explain with AI guide. Reading it changes nothing."><BookOpen size={14} /> Open Explain tutorial</button>
                </div>
                <AiAssistKeyCard onOpenFiles={() => openLearningDestination({ kind: "project", view: "files" })} />
              </div>
            </details>
            </section>
            {DecisionProviderSettings ? <DecisionProviderSettings keysAnchorRef={learningSectionRefs.keys} panelAnchorRef={learningSectionRefs.secondOpinion} onPanelFocus={() => setAiSettingsSection("second-opinion")} /> : null}
            <section className="pane-section compact settings-connector-groups" aria-labelledby="connected-ai-apps-heading" onFocusCapture={(event) => {
              setAiSettingsSection(event.target.closest("#learning-manual-tools") ? "manual-tools" : "connected-apps");
            }}>
            <h3 id="connected-ai-apps-heading">Connected AI apps</h3>
            <details ref={learningSectionRefs.connectedApps} id="learning-connected-apps" className="settings-disclosure">
              <summary data-help="Connect an AI app, choose which projects it may see and what it may do, and answer its requests.">
                <span><strong>Manage apps and permissions</strong><small>Connect a supported AI app or set up another tool manually. Choose its projects and permissions.</small></span>
              </summary>
              <div className="settings-disclosure-body settings-connector-body">
                <div className="settings-guide-callout" data-help="A step-by-step guide to connecting an AI app, choosing its projects, checking that it works and removing its access. Reading it changes nothing.">
                  <div><strong>New to connected apps?</strong><span>Follow the guide before you connect anything.</span></div>
                  <button type="button" className="primary-button" onClick={() => setLearningTutorialId("connected-ai-apps")} data-help="Opens the connected apps guide. Reading it changes nothing."><BookOpen size={14} /> Guide me step by step</button>
                </div>
                <SettingsConnectedAppsView
                  onRecovery={openRecoveryFor}
                  handledFinalRemoveEntryIds={handledFinalRemoveEntryIds}
                  confirm={requestConfirm}
                  projects={connectorSettingsProjects(projects)}
                  onConnected={announceConnectedApp}
                  onFullControlChange={setAiRequestsEnabled}
                  onPendingRequestsChange={setAiRequestsWaiting}
                  onReviewAiPurge={reviewAiPurge}
                />
                <SettingsCliPairingView
                  status={automationStatus}
                  agents={automationAgents}
                  pairing={automationCliPairing}
                  projects={connectorSettingsProjects(projects)}
                  busy={automationBusy}
                  error={automationErrors.cli}
                  onRefresh={() => void refreshAutomation("cli")}
                  onPair={(profile, scopes, projectIds) => void pairAutomationCli(profile, scopes, projectIds)}
                  onRevoke={(agentId) => void revokeAutomation(agentId, "cli")}
                  onForget={(agentId) => void forgetRevokedAutomation(agentId, "cli")}
                  onClearPairing={() => setAutomationCliPairing(null)}
                />
                <details ref={learningSectionRefs.manualTools} id="learning-manual-tools" className="settings-disclosure settings-connector-method">
                  <summary data-help="For tools not in the list: choose what the tool may do and which projects it may see, then copy its access key and connection address into it. The key keeps working until you remove access.">
                    <span><strong>Set up another AI tool manually</strong><small>For AI tools not in the list above. Choose what the tool may do, then copy its access key and the connection address into it.</small></span>
                  </summary>
                  <SettingsAutomationView
                    status={automationStatus}
                    agents={automationAgents}
                    activity={automationActivity}
                    credential={automationCredential}
                    projects={connectorSettingsProjects(projects)}
                    currentFile={preview && preview.nodeId > 0 ? { nodeId: preview.nodeId, displayName: preview.displayName } : null}
                    busy={automationBusy}
                    error={automationErrors.manual}
                    onRefresh={() => void refreshAutomation("manual")}
                    onRegister={(name, scopes, projectIds) => void registerAutomation(name, scopes, projectIds)}
                    onRevoke={(agentId) => void revokeAutomation(agentId, "manual")}
                    onForget={(agentId) => void forgetRevokedAutomation(agentId, "manual")}
                    onGrantRead={(agentId, nodeId) => void grantAutomationRead(agentId, nodeId)}
                    onCopy={(value, label) => void copyAutomationText(value, label)}
                    onClearCredential={() => setAutomationCredential(null)}
                  />
                </details>
              </div>
            </details>
            </section>
            </>
          ) : null}
          {primaryView === "settings" && settingsView === "folders" ? (
            <SettingsFoldersView
              roots={roots}
              rootIsScanning={rootIsScanning}
              startRootScan={startRootScan}
              toggleRoot={toggleRoot}
              unregisterRoot={unregisterRoot}
              latestScanStatus={latestScanStatus}
              scanStatusList={scanStatusList}
              cancelScan={cancelScan}
              onCompactDatabase={() => void compactDatabase()}
              compactBusy={compactBusy}
              onResetAll={() => setResetAllVisible(true)}
              onAddProjects={shellViewer === null ? () => setAddProjectsVisible(true) : undefined}
              onRefreshProjects={() => void refreshProjectsInBackground()}
              onStartOverCancelled={(message) => { setStatusText(message); void loadProjectsLite(); }}
              startOverBlockedReason={mutationBusy
                ? `${finalRemoveExecutionUnknown && !runningMutation ? "Code Hangar can't confirm how the last permanent delete ended. Press Refresh in Recovery to check it, then start over." : "Wait for the backup, move or restore to finish, then start over."} ${RUNNING_TASKS_POINTER}`
                : null}
              refreshBusy={shellIntegrationBusy}
              actionError={foldersActionError}
              onDismissActionError={() => setFoldersActionError(null)}
              detailed={advancedMode}
            />
          ) : null}
          {primaryView === "settings" && settingsView === "appearance" ? (
            <SettingsAppearanceView
              fontSize={appearance.fontSize}
              setFontSize={(fontSize) => setAppearance((current) => ({ ...current, fontSize }))}
              density={appearance.density}
              setDensity={(density) => setAppearance((current) => ({ ...current, density }))}
              contrast={appearance.contrast}
              setContrast={(contrast) => setAppearance((current) => ({ ...current, contrast }))}
              reduceMotion={appearance.reduceMotion}
              setReduceMotion={(reduceMotion) => setAppearance((current) => ({ ...current, reduceMotion }))}
              themeMode={themeMode}
              setThemeMode={(next) => {
                setThemeMode(next);
                setStatusText(next === "oled" ? "Dark mode on." : "Light mode on.");
              }}
              showTopbarNav={showTopbarNav}
              setShowTopbarNav={setShowTopbarNav}
              showAllProjectPaths={showAllProjectPaths}
              setShowAllProjectPaths={setShowAllProjectPaths}
              searchIncludeCode={searchIncludeCodeDefault}
              setSearchIncludeCode={setSearchIncludeCodeDefault}
              demosVisible={demosVisible}
              demoVisibilityAutomatic={showDemoProjects === null}
              setDemosVisible={setShowDemoProjects}
              startupPreferences={startupPreferences}
              setStartupPreferences={setStartupPreferences}
              replayTour={startTour}
              replayTourRef={appearanceTourTriggerRef}
              resetLayout={() => {
                setPaneWidths({ left: DEFAULT_LEFT_PANE_WIDTH, right: DEFAULT_RIGHT_PANE_WIDTH });
                setTreePaneWidth(DEFAULT_TREE_PANE_WIDTH);
                setPaneCollapsed({ left: false, right: false });
                setStatusText("Panel sizes reset.");
              }}
            />
          ) : null}
          {primaryView === "settings" && settingsView === "learning" ? (
            <LearningCenter
              connectorBuild={connectorFrontendBuild}
              completedIds={completedLearningTutorials}
              onStart={setLearningTutorialId}
              onReplayFirstRun={startTour}
              replayTourRef={learningTourTriggerRef}
            />
          ) : null}
          {primaryView === "settings" && settingsView === "learning" ? (
            <section className="pane-section compact settings-help-glossary">
              <SettingsGlossaryCard collapsible />
            </section>
          ) : null}

          {isProjectLayout && previewSession ? (
            <Suspense fallback={null}>
            <SessionDetailsPanel
              session={previewSession}
              preview={sessionPreview}
              linkedProject={previewSessionProject}
              canReveal={previewPolicy.allowSensitiveReveal}
              revealing={sessionRevealing}
              onReveal={revealSessionTokens}
              onOpenProject={selectProject}
              onOpenProtectedSettings={() => showSettings("protection")}
              onCopyPath={copyPath}
            />
            </Suspense>
          ) : isProjectLayout && rightPaneView === "inspector" ? (
            <InspectorView
              mutationCapabilityCheck={mutationCapabilityCheck}
              preview={inspectorPreview}
              folderExplanation={inspectorFolderExplanation}
              context={inspectorContext}
              gitStatus={gitStatus}
              relationships={relationships}
              relationshipsLoading={relationshipsLoading}
              relationshipsMayBeOutOfDate={(graphMap?.outOfDateScans?.length ?? 0) > 0 || relationships?.asLastSaved === true}
              previewOrphanStatus={previewOrphanStatus}
              advancedMode={advancedMode}
              selectedProject={selectedProject}
              mutationAvailable={mutationAvailable}
              mutationLockLoading={mutationLockLoading}
              mutationLockInspection={mutationLockInspection}
              duplicateLoading={duplicateLoading}
              fileOrphanLoading={fileOrphanLoading}
              inspectCurrentFileDuplicates={inspectCurrentFileDuplicates}
              evaluateCurrentFileOrphan={evaluateCurrentFileOrphan}
              inspectCurrentFileLock={inspectCurrentFileLock}
              setPlanTargetNode={setPlanTargetNode}
              setOperationPlan={setOperationPlan}
              setRiskReport={setRiskReport}
              showReview={showReview}
              startCleanupCheck={(nodeId) => void buildPreviewPlan(nodeId)}
              reviewAvailable={!shellViewer}
              setStatusText={setStatusText}
              openNode={(nodeId, projectId) => void openNodeInTree(nodeId, { projectId })}
              connectorBuild={connectorBuild}
              explainPanel={connectorBuild && aiExplainTarget && aiExplainHostedInInspector ? (
                <AiExplainPanel
                  target={aiExplainTarget}
                  docked
                  pos={aiExplainPos}
                  onToggleDock={() => setAiExplainDocked(false)}
                  onClose={() => setAiExplainTarget(null)}
                  onPosChange={setAiExplainPos}
                />
              ) : null}
            />
          ) : null}

          {rightPaneView === "dashboard" ? (
            <section className="pane-section">
              <OverviewView
                mutationCapabilityCheck={mutationCapabilityCheck}
                showFlow={primaryView === "overview"}
                catalogOpen={inventoryReady}
                selectedProjectId={selectedProjectId}
                firstScanJustFinished={readyCardPending}
                realProjectCount={realProjectCount}
                mutationAvailable={mutationAvailable}
                dashboard={dashboard}
                watcherStatus={watcherStatus}
                dashboardLoading={dashboardLoading}
                dashboardError={dashboardLoadError}
                onRetryDashboard={() => {
                  dashboardFailedRevisionRef.current = null;
                  void loadDashboardData();
                }}
                gitStatus={gitStatus}
                adapters={adapters}
                demosVisible={demosVisible}
                demoPreference={showDemoProjects}
                reduceMotion={appearance.reduceMotion}
                formatBytes={formatBytes}
                formatOptionalBytes={formatOptionalBytes}
                onOpenProject={selectProject}
                onAddProjects={() => setAddProjectsVisible(true)}
                onSetShowDemoProjects={setShowDemoProjects}
                onOpenScanFolders={() => showSettings("folders")}
                onUnderstandProject={() => selectedProjectId ? showProjectWorkspace("context") : focusProjectPicker()}
                onOpenSafeManage={() => {
                  if (!selectedProjectId) {
                    focusProjectPicker();
                    return;
                  }
                  // Same as Disk space's Check what could be cleaned: a whole-project check
                  // starts; a whole-project check that exists or is loading is kept (a one-file
                  // check is replaced).
                  if (selectedProject && projectFlowActions.startProjectCleanupCheck) projectFlowActions.startProjectCleanupCheck();
                  else showReview();
                }}
                reviewProjectGroups={reviewProjectGroups}
                reviewInventoryState={!inventoryReady ? "restoring" : realProjectCount === 0 ? "fresh" : sessionInventoryState}
                reviewInventoryRefreshing={sessionInventoryRefreshing}
                reviewInventoryError={sessionInventoryError}
                onRefreshReviewInventory={() => void runProjectDiscovery(0, "sessions")}
                onOpenRecap={() => selectedProjectId ? showProjectWorkspace("recap") : focusProjectPicker()}
                onOpenProjectRecap={openProjectRecap}
                onOpenProjectSpace={(projectId) => {
                  // The size chart lands on the Disk space tab, where the numbers are explained.
                  selectProject(projectId);
                  showProjectWorkspace("space");
                }}
              />
            </section>
          ) : null}

          {rightPaneView === "search" && discoverView === "projects" ? (
            <DiscoverProjectDiscoveryView
              loading={projectDiscoveryLoading}
              error={projectDiscoveryError}
              report={projectDiscoveryReport}
              runProjectDiscovery={runProjectDiscovery}
              addCandidateAsRoot={addDiscoveryCandidateAsRoot}
              addVisibleCandidatesAsRoots={addVisibleDiscoveryCandidatesAsRoots}
              onOpenSession={openSession}
              conversationListRef={discoveryConversationListRef}
              folderSearch={folderSearchResult}
              recentlyAddedPaths={recentlyAddedCandidatePaths}
              onSearchFolder={() => void chooseDeepDiscoveryRoot()}
              onOpenProject={selectProject}
              onRowMenu={showRowMenu}
              onCopyPath={copyRowPath}
            />
          ) : null}

          {rightPaneView === "search" && discoverView === "search" ? (
            <DiscoverSearchView
              documentQuery={documentQuery}
              setDocumentQuery={setDocumentQuery}
              documentScope={documentScope}
              setDocumentScope={setDocumentScope}
              documentProjectInput={documentProjectInput}
              setDocumentProjectInput={setDocumentProjectInput}
              documentProjectResolution={documentProjectResolution}
              documentKind={documentKind}
              setDocumentKind={setDocumentKind}
              documentPathFilter={documentPathFilter}
              setDocumentPathFilter={setDocumentPathFilter}
              documentNameFilter={documentNameFilter}
              setDocumentNameFilter={setDocumentNameFilter}
              documentLimit={documentLimit}
              setDocumentLimit={setDocumentLimit}
              documentSearching={documentSearching && documentSearchIsCurrent}
              runDocumentSearch={runDocumentSearch}
              documentSearchRan={documentSearchRan && documentSearchIsCurrent}
              documentHits={documentSearchIsCurrent ? displayedDocumentHits : []}
              documentSearchTruncated={documentSearchIsCurrent && documentSearchTruncated}
              documentSearchDuration={documentSearchIsCurrent ? documentSearchDuration : null}
              documentSearchError={documentSearchIsCurrent ? documentSearchError : null}
              searchLevel={documentSearchLevel}
              setSearchLevel={setDocumentSearchLevel}
              includeCodeByDefault={searchIncludeCodeDefault}
              deepSearching={deepSearching && documentSearchIsCurrent}
              deepSearchStatus={documentSearchIsCurrent ? deepSearchStatus : null}
              deepSearchNote={documentSearchIsCurrent ? deepSearchNote : null}
              includeGenerated={deepSearchIncludeGenerated}
              setIncludeGenerated={setDeepSearchIncludeGenerated}
              stopDeepSearch={() => { if (deepSearchJob.current) void api.deepSearchCancel(deepSearchJob.current).catch(() => undefined); }}
              openDeepHit={openDeepSearchHit}
              codeSearching={codeSearching && documentSearchIsCurrent}
              codeSearchTruncated={documentSearchIsCurrent && codeSearchTruncated}
              codeSearchNote={documentSearchIsCurrent ? codeSearchNote : null}
              stopCodeSearch={() => { void api.searchCodeCancel().catch(() => undefined); }}
              projects={displayedProjects}
              openDocumentHit={openDocumentHit}
              showFileMenu={showFileMenu}
              selectedProjectId={selectedProjectId}
              showReview={showReview}
              openProject={selectProject}
            />
          ) : null}

          {rightPaneView === "orphans" ? (
            <DiscoverOrphansView
              orphanMode={orphanMode}
              orphanScope={orphanScope}
              setOrphanScope={setOrphanScope}
              orphanMinPreset={orphanMinPreset}
              setOrphanMinPreset={setOrphanMinPreset}
              orphanCustomMiB={orphanCustomMiB}
              setOrphanCustomMiB={setOrphanCustomMiB}
              lostStalePreset={lostStalePreset}
              setLostStalePreset={setLostStalePreset}
              lostKeyword={lostKeyword}
              setLostKeyword={setLostKeyword}
              savedLostPresets={savedLostPresets}
              lostPresetsReady={lostPresetsReady}
              applyLostPreset={applyLostPreset}
              orphanAssetKind={orphanAssetKind}
              setOrphanAssetKind={setOrphanAssetKind}
              orphanMinConfidence={orphanMinConfidence}
              setOrphanMinConfidence={setOrphanMinConfidence}
              advancedMode={advancedMode}
              lostSignals={lostSignals}
              toggleLostSignal={toggleLostSignal}
              lostPresetName={lostPresetName}
              setLostPresetName={setLostPresetName}
              saveLostPreset={saveLostPreset}
              orphanIncludePartial={orphanIncludePartial}
              setOrphanIncludePartial={setOrphanIncludePartial}
              orphanLoading={orphanLoading && orphanSearchIsCurrent && orphanActiveSearchCriteria === currentOrphanSearchCriteria}
              orphanSearchError={orphanSearchError}
              runOrphanSearch={runOrphanSearch}
              stopOrphanAssetSearch={() => stopOrphanAssetSearch(true)}
              lostProjectCandidates={orphanMode === "lost" && orphanSearchIsCurrent ? lostProjectCandidates : null}
              showForgottenProjectMenu={showForgottenProjectMenu}
              selectProject={selectProject}
              showReview={showReview}
              setPlanTargetNode={setPlanTargetNode}
              buildPreviewPlan={buildPreviewPlan}
              orphanCandidates={orphanMode === "assets" && orphanSearchIsCurrent ? orphanCandidates : null}
              openNode={(nodeId, projectId) => void openNode(nodeId, { projectId })}
              showFileMenu={showFileMenu}
              projects={displayedProjects}
              selectedProjectId={selectedProjectId}
            />
          ) : null}

          {rightPaneView === "duplicates" ? (
            <DiscoverDuplicatesView
              duplicateScope={duplicateScope}
              setDuplicateScope={setDuplicateScope}
              preview={preview}
              duplicateMinPreset={duplicateMinPreset}
              setDuplicateMinPreset={setDuplicateMinPreset}
              duplicateCustomMiB={duplicateCustomMiB}
              setDuplicateCustomMiB={setDuplicateCustomMiB}
              duplicateFileKind={duplicateFileKind}
              setDuplicateFileKind={setDuplicateFileKind}
              duplicateLimit={duplicateLimit}
              setDuplicateLimit={setDuplicateLimit}
              duplicateLoading={duplicateLoading && duplicateSearchIsCurrent}
              duplicateSearchError={duplicateSearchError}
              loadDuplicateCandidates={loadDuplicateCandidates}
              duplicateHasRun={duplicateHasRun && duplicateSearchIsCurrent}
              duplicateCandidates={duplicateSearchIsCurrent ? duplicateCandidates : null}
              advancedMode={advancedMode}
              openNode={(nodeId, projectId) => void openNode(nodeId, { projectId })}
              showFileMenu={showFileMenu}
              projects={displayedProjects}
              selectedProjectId={selectedProjectId}
              confirmState={duplicateConfirmState}
              setConfirmState={setDuplicateConfirmState}
            />
          ) : null}

          {rightPaneView === "organize" ? (
            <OrganizeView
              active={primaryView === "discover" && discoverView === "organize"}
              projects={displayedProjects}
              onOpenNode={(nodeId, projectId) => void openNode(nodeId, { projectId })}
              onSafeManageProject={(projectId) => {
                // Arriving in Review & clean starts the check for the whole project.
                selectProject(projectId);
                setPlanTargetNode(null);
                showReview();
              }}
              onReviewNode={(nodeId, projectId, label) => {
                // A model file's own check, not its whole project's.
                selectProject(projectId);
                setPlanTargetNode({ nodeId, label, kind: "file" });
                showReview();
              }}
              onOpenDuplicates={() => showDiscover("duplicates")}
            />
          ) : null}

          {rightPaneView === "activity" ? (
            <RecoveryView
              onRowMenu={showRowMenu}
              onCopyPath={copyRowPath}
              mutationAvailable={mutationAvailable}
              mutationCapabilityCheck={mutationCapabilityCheck}
              mutationMessage={mutationMessage}
              mutationActivity={mutationActivity}
              historyPage={recoveryHistoryPage}
              historyLoading={recoveryHistoryLoading}
              historyError={recoveryHistoryError}
              onHistoryPageChange={changeRecoveryHistoryPage}
              mutationBusy={mutationBusy}
              finalRemoveExecutionUnknown={finalRemoveExecutionUnknown}
              finalRemoveProgress={finalRemoveProgress}
              finalRemoveJobId={finalRemoveJobId}
              finalRemoveBatchId={finalRemoveBatchId}
              finalRemovePreview={finalRemovePreview}
              finalRemovePreviewLoading={finalRemovePreviewLoading}
              finalRemoveUnavailableReason={finalRemoveUnavailableReason}
              finalRemoveResult={finalRemoveResult}
              advancedMode={advancedMode}
              projects={projects}
              appRemovals={appRemovals}
              restoreAppRemoval={restoreAppRemoval}
              refreshMutationActivity={refreshRecoveryData}
              runMutationRestore={runMutationRestore}
              runMutationRestoreElsewhere={runMutationRestoreElsewhere}
              runMutationRestoreAll={runMutationRestoreAll}
              countRestorableFiles={api.mutationRestorableEntries}
              restoreAllProgress={restoreAllProgress}
              restoreAllResult={restoreAllResult}
              onStopRestoreAll={stopRestoreAll}
              onDismissRestoreAll={() => setRestoreAllResult(null)}
              restoreRowOutcomes={restoreRowOutcomes}
              onReviewFinalRemove={reviewFinalRemove}
              onStopFinalRemoveBatch={stopFinalRemoveBatch}
              onDiscoverProjects={() => showDiscover("projects")}
              onOpenReview={() => selectedProjectId === null ? showDiscover("organize") : showReview()}
              focusPath={recoveryFocusPath}
              onClearFocus={() => setRecoveryFocusPath(null)}
              currentFile={preview && preview.nodeId > 0 ? { nodeId: preview.nodeId, displayName: preview.displayName } : null}
              onFileHistoryMutated={(nodeId) => invalidatePreviewCache(nodeId)}
              setStatusText={setStatusText}
              loadRecycleStatus={mutationAvailable ? (operationId) => api.mutationRecycleStatus(operationId) : undefined}
              onOpenBackupFolder={mutationAvailable ? (backupId) => api.mutationBackupFolderReveal(backupId) : undefined}
              onOpenRecycleBin={mutationAvailable ? () => api.mutationRecycleBinOpen() : undefined}
            />
          ) : null}

          {rightPaneView === "zones" && !(primaryView === "settings" && settingsView === "advanced") ? (
            <SettingsProtectionView
              zones={zones}
              zoneAllowSensitiveReveal={zoneAllowSensitiveReveal}
              zoneRelaxNonStrongPreview={zoneRelaxNonStrongPreview}
              onVisibilityChange={changePreviewVisibility}
              zoneShowProtectedMetadata={zoneShowProtectedMetadata}
              setZoneShowProtectedMetadata={setZoneShowProtectedMetadata}
              detailed={advancedMode}
            />
          ) : null}
          </Suspense>
        </RightWorkspace>
      </WorkspaceGrid>

      <footer
        className={[
          "statusbar",
          primaryRunningScan ? "has-scan" : "is-idle",
          backgroundStatusText ? "has-background-work" : "",
          !primaryRunningScan && (appRemovalUndo || outOfDateStatusShown) ? "has-status-action" : "",
          hoverHelp ? "has-hover-help" : ""
        ].filter(Boolean).join(" ")}
      >
        <span className="statusbar-message" role="status" aria-live="polite" aria-atomic="true" title={statusText}>{statusText}</span>
        {primaryRunningScan && primaryRunningScanProgress ? (() => {
          const readout = <>
            <span className="statusbar-scan-track" aria-hidden="true">
              <span
                className={primaryRunningScanProgress.percent == null ? "indeterminate" : ""}
                style={primaryRunningScanProgress.percent == null ? undefined : { width: `${primaryRunningScanProgress.percent}%` }}
              />
            </span>
            {advancedMode ? (
              <span className="statusbar-scan-copy">
                Scan {primaryRunningScanProgress.progressText ? `${primaryRunningScanProgress.progressText} · ` : ""}
                {primaryRunningScanProgress.countText} · {primaryRunningScanProgress.rateText}
                {primaryRunningScan.workerCount ? ` · ${primaryRunningScan.workerCount} thread${primaryRunningScan.workerCount === 1 ? "" : "s"}` : ""}
                {" · "}{primaryRunningScanProgress.bottleneckText}
                {" · "}{primaryRunningScanProgress.timeText}
              </span>
            ) : (
              <span className="statusbar-scan-copy">
                {simpleScanReadout({
                  status: primaryRunningScan,
                  percent: primaryRunningScanProgress.percent,
                  timeText: primaryRunningScanProgress.timeText,
                  target: primaryRunningScanTarget
                })}
              </span>
            )}
          </>;
          // While Find all my projects is scanning, the readout reopens its
          // progress panel; any other scan keeps the plain readout.
          return deepScanProgress && deepScanProgress.phase !== "done" ? (
            <button
              type="button"
              className="statusbar-scan statusbar-scan-button"
              aria-live="off"
              onClick={() => setDeepScanOverlayVisible(true)}
              data-help="Show the progress of Find all my projects. Stop keeps what's already been read."
            >
              {readout}
            </button>
          ) : (
            <span className="statusbar-scan" aria-live="off" data-help="Scan progress. Scanning only reads your files. Stop keeps what's already been read.">
              {readout}
            </span>
          );
        })() : null}
        <span className="statusbar-action-slot">
          {outOfDateStatusShown && !primaryRunningScan ? (
            <button type="button" onClick={showOutOfDateProjects} aria-label="Show projects out of date or missing" data-help="List only the projects that are out of date or missing in the sidebar. Clear there shows every project again. Nothing is scanned.">
              Show
            </button>
          ) : null}
          {appRemovalUndo ? (
            <button type="button" onClick={() => void undoAppRemoval()} aria-label={`Undo removal of ${appRemovalUndo.name}`} data-help={`Put ${appRemovalUndo.name} back in its AI apps' project lists, from the backup Code Hangar just made.`}>
              Undo removal
            </button>
          ) : null}
          {primaryRunningScan ? (
            <button type="button" onClick={() => void cancelScan(primaryRunningScan.jobId)} disabled={primaryRunningScan.state === "cancelling"} data-help="Stop the scan. What's already been read is kept and marked as not fully scanned.">
              {primaryRunningScan.state === "cancelling" ? "Stopping" : "Stop"}
            </button>
          ) : null}
        </span>
        {/* One line each; a message cut short is shown whole on hover (title). */}
        <span className="background-work" title={backgroundStatusText ?? undefined}>{backgroundStatusText ?? ""}</span>
        <span className="hover-help" title={hoverHelp ?? undefined}>{hoverHelp ?? ""}</span>
      </footer>

      <MomentStack
        moments={moments}
        onDismiss={dismissMoment}
        reduceMotion={appearance.reduceMotion}
        pinned={shrinkSuggestion && !tourActive ? (
          <ShrinkSuggestionCard
            suggestion={shrinkSuggestion}
            busy={shrinkSuggestionBusy}
            onShrink={() => void shrinkSuggestionButtons.shrink()}
            onNotNow={() => void shrinkSuggestionButtons.notNow()}
          />
        ) : null}
      />

      {quickOpenVisible ? (
        <Suspense fallback={null}>
        <QuickOpenDialog
          query={quickQuery}
          results={visibleQuickResults}
          starterResults={quickOpenStarterResults}
          projects={displayedProjects}
          searchStatus={quickSearchStatus}
          returnFocus={quickOpenReturnFocusRef.current}
          onQuery={setQuickQuery}
          onClose={() => setQuickOpenVisible(false)}
          onOpen={(result) => {
            setQuickOpenVisible(false);
            if (result.itemKind === "project") {
              selectProject(result.projectId);
              return;
            }
            void openNodeInTree(result.nodeId, { projectId: result.projectId });
          }}
        />
        </Suspense>
      ) : null}

      {contextMenu ? <ContextMenu menu={contextMenu} onClose={() => setContextMenu(null)} /> : null}

      {commandVisible ? (
        <Suspense fallback={null}>
        <CommandDialog
          commands={paletteCommands}
          returnFocus={commandReturnFocusRef.current}
          onClose={() => setCommandVisible(false)}
        />
        </Suspense>
      ) : null}

      {shellOpenChoice ? (
        <Suspense fallback={null}>
          <ShellOpenModeDialog
            inspection={shellOpenChoice}
            onChoose={finishShellOpenChoice}
          />
        </Suspense>
      ) : null}

      {shellIntegration?.defaultGuidePending && !tourActive && !addProjectsVisible && !shellOpenChoice ? (
        <Suspense fallback={null}>
        <ShellDefaultGuideDialog
          busy={shellIntegrationBusy}
          error={shellIntegrationError}
          onOpenSettings={() => void openWindowsDefaultApps()}
          onDismiss={() => void dismissShellDefaultGuide()}
        />
        </Suspense>
      ) : null}

      {shellViewer ? (
        <div className="investigation-banner viewer-mode-banner" role="status">
          <Eye size={18} aria-hidden="true" />
          <div className="investigation-banner-body">
            <strong>Viewer: {shellViewer.project.name}</strong>
            <span className="muted">You&apos;re looking at just {shellViewer.project.path}. It isn&apos;t in your projects, and Code Hangar doesn&apos;t look up its AI conversations.</span>
          </div>
          <button
            type="button"
            className="primary-button"
            onClick={() => void addShellViewerToProjects(shellViewer)}
            disabled={!shellViewer.ready || shellViewerClosing}
            data-help="Add the project folder that holds this to your projects and scan it, like choosing Add it as a project. Scanning only reads your files."
          >
            Add to my projects
          </button>
          <button
            type="button"
            className="secondary-button"
            onClick={() => void closeShellViewerSession(shellViewer, true)}
            disabled={!shellViewer.ready || shellViewerClosing}
            data-help="Close Viewer and go back to your projects. Code Hangar forgets this temporary look; your files don't change."
          >
            {shellViewerClosing ? "Closing…" : shellViewer.ready ? "Exit Viewer" : "Preparing Viewer…"}
          </button>
        </div>
      ) : null}

      {investigation ? (
        <Suspense fallback={null}><FolderInvestigationBanner
          report={investigation}
          busy={investigationBusy}
          discoveryBusy={projectDiscoveryLoading}
          countsOutdated={lookCountsOutdated}
          mutationAvailable={mutationAvailable}
          reviewingFolder={primaryView === "review" && investigation.rootNodeId != null && reviewTargetNodeId === investigation.rootNodeId}
          onReview={() => openInvestigationReview(investigation)}
          onAdd={() => void addInvestigationToProjects()}
          onSearch={() => void chooseDeepDiscoveryRoot(investigation.path)}
          onReveal={() => { api.explorerReveal(investigation.path).catch((error) => setStatusText(String(error))); }}
          onClose={() => void discardCurrentInvestigation()}
        /></Suspense>
      ) : null}

      {addProjectsVisible ? (
        <Suspense fallback={null}><AddProjectsDialog
          welcome={startOverWelcomeNotice}
          onClose={() => setAddProjectsVisible(false)}
          onDeepScan={() => {
            if (deepScanProgress && deepScanProgress.phase !== "done") {
              if (openDeepScanPanel()) setStatusText("Showing where Find all my projects is up to.");
            } else {
              void runGlobalDeepScan();
            }
          }}
          onSearchFolder={() => {
            void chooseDeepDiscoveryRoot();
          }}
          onInvestigate={() => {
            void runInvestigate();
          }}
          deepScanRunning={Boolean(deepScanProgress && deepScanProgress.phase !== "done")}
          actionsBusy={projectDiscoveryLoading || investigationBusy}
          includeLoose={deepScanIncludeLoose}
          onToggleLoose={setDeepScanIncludeLoose}
          includeAgents={deepScanIncludeAgents}
          onToggleAgents={setDeepScanIncludeAgents}
          installedApps={installedApps}
          installedAppsLoading={installedAppsLoading}
          installedAppsError={installedAppsError}
          wslScan={wslScanChoice}
          wslPreferencePending={wslPreferencePending}
          wslPreferenceError={wslPreferenceError}
          onToggleWsl={updateWslScanPreference}
        /></Suspense>
      ) : null}

      {/* The tour's Recovery steps depend on what this version can do: wait for that answer
          (a second or so after first paint) so a step never changes wording mid-tour. */}
      {tourActive && mutationCapabilityCheck !== "checking" ? connectorFrontendBuild ? (
        <PanelBoundary floating onClose={skipTour} closeHelp={TOUR_PANEL_CLOSE_HELP}>
        <Suspense fallback={null}>
          <ConnectorGuidedTour
            mode={tourMode ?? "first-run"}
            hasRealProjects={tourHasRealProjects}
            selectExample={selectTourExample}
            openConnectorSettings={() => showSettings("connector")}
            openLearningCenter={() => showSettings("learning")}
            returnFocus={tourMode === "replay" ? returnReplayFocus : undefined}
            onFinish={finishTour}
            onSkip={skipTour}
          />
        </Suspense>
        </PanelBoundary>
      ) : (
        <PanelBoundary floating onClose={skipTour} closeHelp={TOUR_PANEL_CLOSE_HELP}>
        <Suspense fallback={null}>
          <GuidedTour steps={tourSteps} mode={tourMode ?? "first-run"} productName="Code Hangar" returnFocus={tourMode === "replay" ? returnReplayFocus : undefined} onFinish={finishTour} onSkip={skipTour} />
        </Suspense>
        </PanelBoundary>
      ) : null}

      {draftsVisible ? <Suspense fallback={null}>
        <UnsavedDraftsDialog drafts={unsavedDrafts} valueDrafts={valueDrafts} projects={projects} onClose={() => setDraftsVisible(false)}
          onOpen={(draft) => openDraftForEditing(draft, "edit")}
          onCopy={(draft) => {
            if (!navigator.clipboard) {
              setStatusText("Couldn't copy: the clipboard isn't available. Open the file and copy the text from the editor.");
              return;
            }
            void navigator.clipboard.writeText(draft.text)
              .then(() => setStatusText(`Copied the unsaved text of ${draft.displayName}.`))
              .catch(() => setStatusText("Couldn't copy: the clipboard isn't available. Open the file and copy the text from the editor."));
          }}
          onOpenValues={(draft) => openDraftForEditing(draft, "values")}
          onDiscardValues={(draft) => {
            void requestConfirm(`Discard ${draft.draftCount} unsaved ${draft.draftCount === 1 ? "value" : "values"} in ${draftQuestionName(draft, projects.find((project) => project.id === draft.projectId))}? The file itself doesn't change.`, {
              confirmLabel: draft.draftCount === 1 ? "Discard 1 value" : `Discard ${draft.draftCount} values`,
              cancelLabel: "Keep them",
              tone: "danger",
              acknowledgeLabel: "I understand these unsaved values will be lost."
            }).then((confirmed) => {
              if (confirmed) discardValueDrafts(draft.projectId, draft.nodeId);
            });
          }}
          onDiscard={(draft) => {
            void discardTextDraft(fileDraftKey(draft.projectId, draft.nodeId));
          }} />
      </Suspense> : null}

      {learningTutorialId ? (
        <Suspense fallback={null}>
          <LearningWizardDialog
            tutorialId={learningTutorialId}
            connectorBuild={connectorFrontendBuild}
            onClose={closeLearningTutorial}
            onComplete={completeLearningTutorial}
            onOpenDestination={openLearningDestination}
          />
        </Suspense>
      ) : null}

      {deepScanProgress && deepScanOverlayVisible ? (
        <Suspense fallback={null}><DeepScanProgressOverlay
          progress={deepScanProgress}
          scanStatus={buildScanStatus}
          buildProjects={buildProjects}
          onHide={() => {
            setDeepScanOverlayVisible(false);
            if (deepScanProgress.phase === "done") {
              setDeepScanProgress(null);
            } else {
              setStatusText(
                deepScanProgress.phase === "building"
                  ? "Reading your projects' files continues in the background."
                  : "Find all my projects continues in the background."
              );
            }
          }}
          onRetry={() => void recoverDeepScan()}
          onStop={() => void stopDeepScan()}
          detailed={advancedMode}
          onOpenProjects={() => {
            setDeepScanOverlayVisible(false);
            setDeepScanProgress(null);
            setReadyCardPending(true);
            showOverview();
          }}
          onReviewSuggestions={() => {
            setDeepScanOverlayVisible(false);
            setDeepScanProgress(null);
            showDiscover("projects");
          }}
        /></Suspense>
      ) : null}

      {resetAllVisible ? (
        <Suspense fallback={null}><StartOverDialog
          connectorBuild={connectorFrontendBuild}
          projectCount={projects.filter((project) => !isDemoProject(project)).length}
          rootCount={roots.length}
          onCancel={() => setResetAllVisible(false)}
          onConfirm={(choice) => {
            setResetAllVisible(false);
            void resetAllProjects(choice);
          }}
        /></Suspense>
      ) : null}

      {cliToolsTarget ? (
        <Suspense fallback={null}><ProjectCliToolsDialog
          key={cliToolsTarget.id}
          projectId={cliToolsTarget.id}
          projectName={cliToolsTarget.name}
          initialState={cliToolCache[cliToolsTarget.id] ?? null}
          onClose={() => setCliToolsTarget(null)}
          onChanged={(next, line) => cliToolsChanged(cliToolsTarget.id, next, line)}
        /></Suspense>
      ) : null}

      {removeProjectTarget ? (
        <Suspense fallback={null}><RemoveProjectDialog
          project={removeProjectTarget}
          loadNotesSummary={() => api.projectRemovalSummary(removeProjectTarget.id)}
          onCancel={() => setRemoveProjectTarget(null)}
          onConfirm={(opts) => void confirmRemoveProject(opts)}
          secondOpinion={SecondOpinionSlot ? ({ fromHangar }) => secondOpinionFor({ kind: "appListRemoval", projectId: removeProjectTarget.id, fromHangar }) : undefined}
        /></Suspense>
      ) : null}

      {/* When the Inspector cannot host the panel, including while it is auto-collapsed on a narrow
          window, "dock" pins Explain this to the window edge. "Pop out" returns it to a draggable
          float, so the panel remains reachable on every screen and at every supported width. */}
      {connectorBuild && aiExplainTarget && !aiExplainHostedInInspector ? (
        <PanelBoundary floating resetKey={aiExplainKey(aiExplainTarget, "explain")} onClose={() => setAiExplainTarget(null)}>
        <Suspense fallback={null}>
        <AiExplainPanel
          target={aiExplainTarget}
          docked={false}
          edge={aiExplainDocked}
          collapsed={aiExplainDocked && aiExplainCollapsed}
          onToggleCollapse={() => setAiExplainCollapsed((value) => !value)}
          pos={aiExplainPos}
          onToggleDock={() => setAiExplainDocked((value) => !value)}
          onClose={() => setAiExplainTarget(null)}
          onPosChange={setAiExplainPos}
        />
        </Suspense>
        </PanelBoundary>
      ) : null}

      {changeUnlockTarget ? (
        <Suspense fallback={null}>
          <ChangeAccessDialog
            projectName={changeUnlockTarget.name}
            nextStep={changeUnlockNext?.kind === "mode" ? `Then ${changeUnlockNext.mode === "values" ? "Values" : "Edit text"} opens for this file.`
              : connectorFrontendBuild && changeUnlockNext?.kind === "rewrite" ? "Then Suggest a change opens with your selected text."
              : changeUnlockNext?.kind === "draft" ? `Then ${changeUnlockNext.displayName} opens with your unsaved changes.`
              : null}
            onCancel={() => {
              setChangeUnlockTarget(null);
              setChangeUnlockNext(null);
            }}
            onUnlock={async () => {
              const project = changeUnlockTarget;
              const next = changeUnlockNext;
              // One Windows question covers every save of the person's own reviewed changes
              // in this project until editing is off again.
              try {
                await api.editingSessionStart(project.id);
              } catch (error) {
                setStatusText(backendErrorLine(error, "turn on editing"));
                return;
              }
              setUnlockedChangeProjectId(project.id);
              setChangeUnlockTarget(null);
              setChangeUnlockNext(null);
              setStatusText(`Editing is on for ${project.name}. Nothing is saved until you review and save a change; saves here don't ask Windows again until editing is off.`);
              // Continue the task that asked for editing.
              if (next?.kind === "mode" && project.id === selectedProjectId) setPreviewMode(next.mode);
              if (next?.kind === "rewrite" && next.target.projectId === project.id) {
                setRewriteTarget(next.target);
                setRewriteFileName(next.fileName);
              }
              if (next?.kind === "draft" && next.projectId === project.id) {
                if (project.id === selectedProjectId) {
                  void openNodeInTree(next.nodeId, { projectId: next.projectId, mode: next.mode });
                } else {
                  // Editing was turned on for the project being opened. If it never opens,
                  // turn editing off again rather than leave it on for a project not shown.
                  void openNode(next.nodeId, { projectId: next.projectId, mode: next.mode }).then((opened) => {
                    if (!opened) setUnlockedChangeProjectId((current) => (current === project.id ? null : current));
                  });
                }
              }
            }}
          />
        </Suspense>
      ) : null}

      {connectorBuild && rewriteTarget ? (
        <Suspense
          fallback={(
            <div className="modal-overlay" role="status" aria-live="polite">
              <div className="modal rewrite-dialog">
                <p className="muted">Opening Suggest a change…</p>
              </div>
            </div>
          )}
        >
          <RewriteDialog
            target={rewriteTarget}
            fileName={rewriteFileName}
            onClose={() => setRewriteTarget(null)}
            onRun={runRewrite}
            onApply={applyRewriteSuggestion}
            onUndo={async (nodeId, sessionId) => (
              await undoRewriteSession(nodeId, sessionId, rewriteTarget.projectId)
            ) !== null}
          />
        </Suspense>
      ) : null}

      {finalRemoveReview ? (
        <Suspense
          fallback={(
            <div className="dialog-backdrop" role="status" aria-live="polite">
              <div className="command-dialog final-remove-review-dialog"><p className="muted">Opening Delete permanently…</p></div>
            </div>
          )}
        >
          <FinalRemoveReviewDialog
            preview={finalRemoveReview.preview}
            scope={finalRemoveReview.scope}
            busy={mutationBusy}
            canStop={Boolean(finalRemoveJobId && finalRemoveBatchId)}
            progress={finalRemoveProgress}
            result={finalRemoveResult}
            error={finalRemoveError}
            onCancel={closeFinalRemoveReview}
            onConfirm={runFinalRemoveBatch}
            onStop={stopFinalRemoveBatch}
            onlyEntryIds={finalRemoveReview.onlyEntryIds}
            secondOpinion={SecondOpinionSlot ? ({ groupIds }) => secondOpinionFor(groupIds.length === 1
              ? { kind: "recoveryDelete", previewId: finalRemoveReview.preview.previewId, digest: finalRemoveReview.preview.previewDigest, groupId: groupIds[0] }
              : null) : undefined}
          />
        </Suspense>
      ) : null}

      {listRemovalRequest ? (
        <Suspense fallback={null}><RemoveFromListDialog
          message={listRemovalRequest.message}
          loadSummary={listRemovalRequest.loadSummary}
          onCancel={() => resolveListRemoval(null)}
          onConfirm={(choice) => resolveListRemoval(choice)}
        /></Suspense>
      ) : null}

      {confirmRequest ? (
        <Suspense fallback={null}>
        <ConfirmActionDialog
          message={confirmRequest.message}
          confirmLabel={confirmRequest.confirmLabel}
          cancelLabel={confirmRequest.cancelLabel}
          tone={confirmRequest.tone}
          acknowledgeLabel={confirmRequest.acknowledgeLabel}
          extra={confirmRequest.extra}
          onCancel={() => resolveConfirm(false)}
          onConfirm={() => resolveConfirm(true)}
        />
        </Suspense>
      ) : null}

      {reviewDelete.session ? (
        <Suspense
          fallback={(
            <div className="dialog-backdrop" role="status" aria-live="polite">
              <div className="command-dialog"><p className="muted">Opening Delete…</p></div>
            </div>
          )}
        >
          {/* Mounted here, not inside Review & clean: a route change never resets a
              running delete, and the dialog can't be closed while it runs. */}
          <DeleteFilesHost
            key={reviewDelete.session.plan.planId}
            backupLevel={mutationBackupLevel}
            plan={reviewDelete.session.plan}
            target={reviewDelete.session.target}
            progress={mutationProgress}
            onStop={cancelMutation}
            onClose={reviewDelete.close}
            onFinished={(summary, context) => void reviewDelete.finished(summary, context)}
            onBusyChange={onDeleteFilesBusyChange}
            secondOpinion={secondOpinionPlanJob ? (mode, links) => deleteSecondOpinionFor(secondOpinionPlanJob, mode, links) : undefined}
            backupOnly={deleteInTemporaryLook}
            onShowInFileExplorer={() => {
              api.explorerReveal(reviewDelete.session?.target.path ?? "").catch((error) => setStatusText(String(error)));
            }}
          />
        </Suspense>
      ) : null}

      {recoveryState?.pending && !recoveryFrozen ? (
        interruptedDeletesOnly(recoveryState) ? (
          <Suspense fallback={null}>
            <InterruptedDeleteDialog
              operations={recoveryState.operations}
              targetName={(operation) => interruptedDeleteTargetName(operation, mutationActivity)}
              showTechnical={advancedMode}
              checking={recoveryResolving !== null}
              onCheck={() => void resolveRecovery("rollback")}
              checkedOnce={recycleCheckedOnce}
              onRecycleChoice={(decision) => void resolveRecovery(decision)}
              onLater={() => {
                freezeRecovery();
                setStatusText(INTERRUPTED_DELETE_LATER);
              }}
            />
          </Suspense>
        ) : (
          <RecoveryRequiredDialog
            state={recoveryState}
            showTechnical={advancedMode}
            resolving={recoveryResolving === null ? null : "rollback"}
            onRollback={() => void resolveRecovery("rollback")}
            onFreeze={freezeRecovery}
          />
        )
      ) : null}
    </div>
    </FileActionsHelpContext.Provider>
  );
}

// Always-on agent tools (Hermes, NemoClaw, OpenClaw). Their chats get their own
// sidebar group and don't make a project
// count as having AI conversations. Matches DiscoverView isHermesSessionGroup.
function isHermesSessionKind(kind: string) {
  const lower = kind.toLocaleLowerCase();
  return lower.includes("hermes") || lower.includes("nemoclaw") || lower.includes("openclaw");
}

/** "Agent chats (Hermes, NemoClaw)": names exactly the tools the group holds. */
function agentChatsGroupTitle(sessions: SessionDiscoveryCandidate[]) {
  const kinds = sessions.map((session) => session.sessionKind.toLocaleLowerCase());
  const tools = [
    kinds.some((kind) => kind.includes("hermes")) ? "Hermes" : null,
    kinds.some((kind) => kind.includes("nemoclaw")) ? "NemoClaw" : null,
    kinds.some((kind) => kind.includes("openclaw")) ? "OpenClaw" : null
  ].filter((tool): tool is string => tool != null);
  return tools.length > 0 ? `Agent chats (${tools.join(", ")})` : "Agent chats";
}

/** Adds the final full stop to an error message that lacks one. */
function asSentence(text: string) {
  const trimmed = text.trim();
  return /[.!?]$/.test(trimmed) ? trimmed : `${trimmed}.`;
}

function initialDeepScanStages(installedApps: InstalledApp[], includeWsl: boolean): DeepScanStage[] {
  return deepScanSourceLabels(installedApps, includeWsl).map((label) => ({ label }));
}

const SidebarSessionGroup = memo(function SidebarSessionGroup({
  title,
  kind,
  sessions,
  defaultCollapsed,
  previewLimit,
  openSession,
  showSessionMenu,
  projectId,
  onOpenProject,
  forceExpanded
}: {
  title: string;
  kind: "project" | "independent" | "hermes";
  sessions: SessionDiscoveryCandidate[];
  defaultCollapsed?: boolean;
  previewLimit?: number;
  openSession: (session: SessionDiscoveryCandidate) => void;
  showSessionMenu: (session: SessionDiscoveryCandidate, event: MouseEvent<HTMLElement>) => void;
  /** For project groups: jump straight to the project this group belongs to. */
  projectId?: number;
  onOpenProject?: (projectId: number) => void;
  forceExpanded?: boolean;
}) {
  // Project groups start collapsed. Independent opts out so its recent sessions stay visible.
  const [collapsed, setCollapsed] = useState(defaultCollapsed ?? true);
  const [showAll, setShowAll] = useState(false);
  if (sessions.length === 0) return null;
  const expanded = Boolean(forceExpanded) || !collapsed;
  const preview = previewSidebarSessionItems(sessions, {
    searchActive: Boolean(forceExpanded),
    showAll,
    itemLimit: previewLimit
  });
  return (
    <div className={`session-sidebar-group ${kind}`}>
      <div className="session-sidebar-group-head">
      <button
        type="button"
        className="session-sidebar-group-header"
        aria-expanded={expanded}
        onClick={() => setCollapsed((value) => !value)}
        data-help={
          kind === "project"
            ? `AI conversations linked to ${title}. Click to show or hide them.`
            : kind === "hermes"
              ? "Chats from always-on agent tools. There can be many, so they're kept apart and start collapsed."
              : "Conversations that aren't linked to a project you added. Click to show or hide them."
        }
      >
        {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        <span>{title}</span>
        <small>{sessions.length}</small>
      </button>
      {projectId != null && onOpenProject ? (
        <button
          type="button"
          className="session-group-open-project"
          onClick={() => onOpenProject(projectId)}
          aria-label={`Open project ${title}`}
          data-help={`Open ${title} with its files and project docs.`}
        >
          <FolderOpen size={13} />
        </button>
      ) : null}
      </div>
      {expanded ? (
        <div className="context-list compact">
          {preview.visibleSessions.map((session) => {
            const rowNote = sessionRowNote(session, kind);
            return (
              <button
                className="context-row"
                key={`${session.sourceKind}-${session.path}`}
                type="button"
                data-help={`${displayAppText(session.sessionKind)} conversation. ${sessionAssociationHelpText(session)} Opening it only reads it, and secrets are hidden.`}
                onClick={() => openSession(session)}
                onContextMenu={(event) => showSessionMenu(session, event)}
              >
                <span className="row-main">
                  <span className="row-title">
                    <strong>{session.displayName}</strong>
                    <AppBadge meta={sessionAppMeta(session)} suffix=" conversation" />
                  </span>
                  {rowNote ? <small>{rowNote}</small> : null}
                </span>
              </button>
            );
          })}
          {preview.canToggle ? (
            <button
              type="button"
              className="session-group-more"
              onClick={() => setShowAll((value) => !value)}
              data-help={forceExpanded ? "Show every matching conversation in this group, or only the first few." : "Show every conversation in this group, or only the most recent ones."}
            >
              {showAll
                ? (forceExpanded ? "Show fewer matches" : "Show fewer")
                : (forceExpanded ? `Show all matches (${sessions.length})` : `Show all conversations (${sessions.length})`)}
            </button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
});

// Inside a group the group name is not repeated on each row: the row shows
// only what the group title doesn't already say.
function sessionRowNote(session: SessionDiscoveryCandidate, kind: "project" | "independent" | "hermes") {
  if (kind === "independent" && session.association === "unregistered_project_reference") {
    return "Mentions a folder you haven't added";
  }
  return session.modifiedMs != null ? formatTimestamp(session.modifiedMs) : null;
}

function workspaceEyebrow(view: PrimaryView, discoverView: DiscoverView) {
  if (view === "settings") return SECTION_LABELS.settings;
  if (view === "recovery") return SECTION_LABELS.recovery;
  return workspaceSection(view, discoverView) === "review" ? SECTION_LABELS.review : SECTION_LABELS.projects;
}

function workspaceTitle(view: PrimaryView, discoverView: DiscoverView, settingsView: SettingsView) {
  if (view === "overview") return "Overview";
  if (view === "review") return "Cleanup check";
  if (view === "recovery") return SECTION_LABELS.recovery;
  if (view === "discover") {
    if (discoverView === "projects") return "Find projects and AI conversations";
    return discoverViewLabel(discoverView);
  }
  return settingsViewLabel(settingsView);
}

export function workspaceTutorialId(
  view: PrimaryView,
  projectView: ProjectView,
  discoverView: DiscoverView,
  settingsView: SettingsView,
  connectorBuild: boolean
): LearningTutorialId {
  if (view === "project") {
    if (projectView === "recap") return "what-changed";
    if (projectView === "files") return "files-and-editing";
    if (projectView === "sessions") return "sessions-and-connections";
    return "project-workspace";
  }
  if (view === "discover") return discoverView === "projects" ? "find-projects" : "discover";
  if (view === "review") return "review-and-clean";
  if (view === "recovery") return "recovery";
  if (view === "settings") {
    if (settingsView === "protection") return "protected-locations";
    if (settingsView === "connector" && connectorBuild) return "connected-ai-apps";
    if (settingsView === "folders") return "scan-maintenance";
    if (settingsView === "learning") return "first-steps";
    return "appearance-and-windows";
  }
  return "first-steps";
}

function workspaceHelpConcept(
  view: PrimaryView,
  discoverView: DiscoverView,
  settingsView: SettingsView
): BeginnerHelpConcept | null {
  if (view === "overview") return "overview";
  if (view === "recovery") return "recover";
  // Each screen's "?" explains that screen's own concept (BeginnerHelp.tsx).
  if (view === "discover") {
    if (discoverView === "projects") return "findProjects";
    if (discoverView === "lost") return "forgotten";
    if (discoverView === "assets") return "unreferenced";
    if (discoverView === "duplicates") return "duplicates";
    if (discoverView === "organize") return "storageOverview";
    return "searchInside";
  }
  if (view === "settings") {
    if (settingsView === "protection") return "protected";
    if (settingsView === "folders") return "scan";
    if (settingsView === "advanced") return "advanced";
    if (settingsView === "appearance") return "appearance";
    if (settingsView === "connector") return "aiAssistance";
    if (settingsView === "learning") return "guides";
  }
  return null;
}

function WorkspaceConceptHelp({ view, discoverView, settingsView }: {
  view: PrimaryView;
  discoverView: DiscoverView;
  settingsView: SettingsView;
}) {
  const concept = workspaceHelpConcept(view, discoverView, settingsView);
  return concept ? <Suspense fallback={null}><ConceptHelp concept={concept} /></Suspense> : null;
}

function workspaceDescription(view: PrimaryView, discoverView: DiscoverView, settingsView: SettingsView, fileActions: boolean | null) {
  if (view === "overview") return "See your projects, what your AI tools changed and what's still scanning. Nothing changes here.";
  if (view === "review") return "See what belongs only to this project, what else uses it and what's private, before you decide. Checking changes nothing.";
  if (view === "recovery") return fileActions
    ? `${recoveryNavigationHelp(true)} Backups and past actions are listed here too.`
    : recoveryNavigationHelp(fileActions);
  if (view === "discover") {
    if (discoverView === "projects") return "See what your AI apps keep on this PC and choose what to add. Nothing is sent anywhere.";
    if (discoverView === "lost") return "See projects you've added that look untouched, and why. A reason to look, not a reason to delete.";
    if (discoverView === "assets") return "Media, model and data files that nothing in your projects links to. That's a hint, not proof: another program may still need them.";
    if (discoverView === "duplicates") return "Find files that look the same, and see where each copy is used. Nothing is moved or deleted here.";
    if (discoverView === "organize") return "See where your projects and model files take space. Nothing changes here.";
    return "Search the words inside your project docs, and inside code or AI conversations if you choose. Private and protected files are never read.";
  }
  if (settingsView === "protection") return PROTECTED_FILES_SUMMARY;
  if (settingsView === "appearance") return "Change text size, theme and layout. Startup choices are further down.";
  if (settingsView === "learning") return "Step-by-step guides for every main task. Guides only explain; they change nothing.";
  if (settingsView === "models") return "This setting has moved.";
  // Edition-gated so the Local bundle never carries AI copy (scripts/check-frontend-edition.mjs).
  if (settingsView === "connector") return aiAssistanceDescription;
  if (settingsView === "advanced") return "See which version you have, how hard Code Hangar works your PC, and save a support file. No safety rule changes here.";
  return "See the folders you've added, and pause or re-scan them. Removing one from Code Hangar never touches its files.";
}

// Status bar: a short present-tense state. performanceHelpText carries the detail.
function performanceStatusText(mode: PerformanceMode) {
  switch (mode) {
    case "max":
      return "Maximum selected for new big scans.";
    case "priority":
      return "Faster selected for new big scans.";
    default:
      return "Balanced selected for new big scans.";
  }
}

function performanceHelpText(mode: PerformanceMode) {
  switch (mode) {
    case "max":
      return "Maximum: new big scans can use all of your processor and run at higher priority while they last. When nothing is running, Code Hangar stays at normal priority.";
    case "priority":
      return "Faster: new big scans use about three quarters of your processor and run at higher priority while they last.";
    default:
      return "Balanced: big scans use normal priority and part of your processor. Choose it when you want your PC to stay responsive while you work.";
  }
}

function ResourceMeter() {
  const [usage, setUsage] = useState<ProcessResourceUsage | null>(null);
  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const tick = async () => {
      if (!active) return;
      if (typeof document !== "undefined" && document.hidden) {
        timer = setTimeout(() => void tick(), 30_000);
        return;
      }
      try {
        const next = await api.processResourceUsage();
        if (active) setUsage(next);
      } catch {
        // Best-effort live meter; ignore transient sampling errors.
      }
      if (active) timer = setTimeout(() => void tick(), 10_000);
    };
    void tick();
    return () => {
      active = false;
      if (timer) clearTimeout(timer);
    };
  }, []);

  if (!usage || !usage.sampled) return null;
  const cpu = Math.round(usage.cpuPercent);
  const ram = usage.memoryWorkingSetBytes != null ? formatBytes(usage.memoryWorkingSetBytes) : null;
  const systemUsed =
    usage.totalMemoryBytes != null && usage.availableMemoryBytes != null
      ? `Your PC is using ${formatBytes(usage.totalMemoryBytes - usage.availableMemoryBytes)} of its ${formatBytes(usage.totalMemoryBytes)} of memory`
      : null;
  const help =
    [
      `Code Hangar is using about ${cpu}% of your CPU`,
      usage.memoryWorkingSetBytes != null ? `and about ${formatBytes(usage.memoryWorkingSetBytes)} of memory` : null
    ]
      .filter(Boolean)
      .join(" ") + ". "
    + [systemUsed, usage.gpuSummary].filter(Boolean).map((part) => `${part}. `).join("")
    + "Measured on this PC about every 10 seconds while the window is open. Nothing is sent anywhere.";
  return (
    <div className="resource-meter" data-help={help} aria-label={`Code Hangar is using ${cpu} percent of CPU and ${ram ? `${ram} of memory` : "memory not measured yet"}`}>
      <Activity size={14} aria-hidden="true" />
      <span className="resource-meter-metric"><b>{cpu}%</b> CPU</span>
      <span className="resource-meter-sep" aria-hidden="true">·</span>
      <span className="resource-meter-metric">{ram ? <><b>{ram}</b> RAM</> : "RAM not measured yet"}</span>
    </div>
  );
}

// Memoized sidebar project row. Extracted so it re-renders only when its own
// props change — not on every App re-render (session select, theme toggle,
// status-text ticks, tab switches). The parent still owns the archived divider
// and the render/skip decision; this component is just the row button. All props
// are primitives or references that stay stable while the project list is
// unchanged (selectProject/showProjectMenu keep the same identity unless the
// selected project, plan job or workspace load-status changes).
const ProjectRow = memo(function ProjectRow({
  project,
  state,
  watchBadge,
  watchReason,
  isSelected,
  keepSelectedArchivedVisible,
  showPath,
  sidebarPath,
  onSelect,
  onContextMenu,
  location = null
}: {
  project: ProjectSummary;
  state: ProjectScanState;
  watchBadge: string | null;
  watchReason: string;
  isSelected: boolean;
  keepSelectedArchivedVisible: boolean;
  showPath: boolean;
  sidebarPath: string;
  onSelect: (projectId: number) => void;
  onContextMenu?: (project: ProjectSummary, event: MouseEvent<HTMLElement>) => void;
  /** Set by Refresh when the folder can't be found or its drive isn't connected. */
  location?: (ProjectLocation & { status: MarkedLocationStatus }) | null;
}) {
  // A brief "Up to date" tick when an out-of-date project becomes current again.
  const previousBadgeRef = useRef(watchBadge);
  const [upToDatePulse, setUpToDatePulse] = useState(0);
  useEffect(() => {
    const previous = previousBadgeRef.current;
    previousBadgeRef.current = watchBadge;
    if ((previous === "stale" || previous === "needs_scan") && !watchBadge) setUpToDatePulse(Date.now());
  }, [watchBadge]);
  return (
    <button
      className={`project-row project-${state} ${isSelected ? "selected" : ""} ${keepSelectedArchivedVisible ? "selected-archived" : ""} ${location ? `project-location-${location.status}` : ""}`}
      type="button"
      data-help={location ? locationHelp(location) : `${keepSelectedArchivedVisible ? "Shown because it's the project you have open. " : ""}Open ${project.name}. ${projectStateHelp(state)} ${watchReason}${onContextMenu ? " Right-click for more actions." : " Viewer is read-only."}`}
      onClick={() => onSelect(project.id)}
      onContextMenu={onContextMenu ? (event) => onContextMenu(project, event) : undefined}
    >
      <span className="row-icon"><Folder size={16} /></span>
      <span className="row-main">
        <span className="row-title">
          <strong>{project.name}</strong>
        </span>
        <AppBadges metas={projectAppMetas(project).filter((meta) => meta.slug !== "other")} suffix=" project" />
        <small>{projectStateSummary(state === "outdated" && watchBadge ? "scanned" : state, project.contextCount)}</small>
        {project.antigravityName ? <small className="project-aka" title={`Named "${project.antigravityName}" in Antigravity. The folder is ${project.name}.`}>named <strong>{project.antigravityName}</strong> in Antigravity</small> : null}
        {showPath ? <small className="project-path" title={sidebarPath}>{compactLocalPath(sidebarPath)}</small> : null}
      </span>
      <span className="project-status-slot">
        {isDemoProject(project) ? <span className="project-status-pill demo">Example</span> : null}
        {location ? <span className={`project-status-pill location-${location.status}`}>{locationPillLabel(location.status)}</span> : null}
        {/* Exactly one status pill, by priority: an active scan
            wins (so a scanning project never also shows "Needs
            scan"), then the live watcher state, then a partial
            inventory. "Scanned" shows nothing. */}
        {location ? null : state === "scanning" ? (
          <span className="project-status-pill scanning">{projectStateLabel("scanning")}</span>
        ) : watchBadge ? (
          <span className={`project-status-pill watch-${watchBadge}`} title={projectWatchLabel(watchBadge)}>{projectWatchLabel(watchBadge)}</span>
        ) : state === "outdated" ? (
          <span className="project-status-pill outdated">{projectStateLabel("outdated")}</span>
        ) : upToDatePulse ? (
          <SuccessPulse key={upToDatePulse} label="Up to date" onDone={() => setUpToDatePulse(0)} />
        ) : null}
        {project.pinned ? <Pin size={14} /> : null}
      </span>
    </button>
  );
});

function projectStateLabel(state: ProjectScanState) {
  switch (state) {
    case "scanning":
      return "Scanning";
    case "outdated":
      return "Out of date";
    case "scanned":
    default:
      return "Up to date";
  }
}

function projectStateSummary(state: ProjectScanState, contextCount: number) {
  const docsText = `${contextCount} project ${contextCount === 1 ? "doc" : "docs"}`;
  switch (state) {
    case "scanning":
      return `Scanning now · at least ${docsText}`;
    case "outdated":
      return `Out of date · at least ${docsText}`;
    case "scanned":
    default:
      return docsText;
  }
}

function projectStateHelp(state: ProjectScanState) {
  switch (state) {
    case "scanning":
      return "Code Hangar is scanning this folder now, so its file list may still be incomplete.";
    case "outdated":
      return "This folder changed since the last scan, wasn't fully scanned, can't be found, or hasn't been checked since Code Hangar opened. Re-scan it, or check whether the folder was moved.";
    case "scanned":
    default:
      return "Fully scanned.";
  }
}

function projectOverlapWarning(project: ProjectSummary, projects: ProjectSummary[]) {
  if (isDemoProject(project)) return null;
  const projectPath = normalizeProjectRootPath(project.path);
  if (!projectPath) return null;
  const parents: ProjectSummary[] = [];
  const children: ProjectSummary[] = [];
  for (const candidate of projects) {
    if (candidate.id === project.id || isDemoProject(candidate)) continue;
    const candidatePath = normalizeProjectRootPath(candidate.path);
    if (!candidatePath || candidatePath === projectPath) continue;
    if (projectPath.startsWith(`${candidatePath}/`)) {
      parents.push(candidate);
    } else if (candidatePath.startsWith(`${projectPath}/`)) {
      children.push(candidate);
    }
  }
  parents.sort((left, right) => right.path.length - left.path.length);
  children.sort((left, right) => left.name.localeCompare(right.name));
  const parts: string[] = [];
  const nearestParent = parents[0];
  if (nearestParent) {
    parts.push(`This project is inside another project, "${nearestParent.name}", so its files may also show up there.`);
  }
  if (children.length > 0) {
    const childNames = children.slice(0, 3).map((child) => `"${child.name}"`).join(", ");
    const extra = children.length > 3 ? ` and ${children.length - 3} more` : "";
    parts.push(`It also contains ${children.length === 1 ? "another project" : "other projects"} you added: ${childNames}${extra}.`);
  }
  if (parts.length === 0) return null;
  return `${parts.join(" ")} Keep only one of them if you want each file listed once. Removing a project from Code Hangar never touches its files.`;
}

function normalizeProjectRootPath(path: string) {
  return path
    .replace(/\\/g, "/")
    .replace(/^\/\/\?\/UNC\//i, "//")
    .replace(/^\/\/\?\//i, "")
    .replace(/\/+$/g, "")
    .toLocaleLowerCase();
}

function sizePresetToBytes(preset: string, customMiB: number) {
  switch (preset) {
    case "10m":
      return 10 * MIB;
    case "100m":
      return 100 * MIB;
    case "1g":
      return GIB;
    case "custom":
      return Math.max(0, customMiB) * MIB;
    default:
      return 0;
  }
}

function deriveFootprintFromRootItems(project: ProjectSummary | null, items: NavItem[]): ProjectFootprintSummary | null {
  if (!project || items.length === 0) {
    return null;
  }
  const totals = items.reduce(
    (acc, item) => {
      acc.apparent += item.aggregateApparentBytes ?? 0;
      if (item.aggregateAllocatedBytes != null) {
        acc.allocated += item.aggregateAllocatedBytes;
        acc.hasAllocated = true;
      }
      if (item.aggregatePhysicalBytes != null) {
        acc.physical += item.aggregatePhysicalBytes;
        acc.hasPhysical = true;
      }
      acc.partial = acc.partial || item.aggregateBytesPartial || !item.fullyScanned || item.scanError != null;
      return acc;
    },
    { apparent: 0, allocated: 0, physical: 0, hasAllocated: false, hasPhysical: false, partial: false }
  );

  return {
    projectId: project.id,
    name: project.name,
    path: project.path,
    apparentBytes: totals.apparent,
    allocatedBytes: totals.hasAllocated ? totals.allocated : null,
    physicalBytes: totals.hasPhysical ? totals.physical : null,
    footprintPartial: totals.partial
  };
}

function clamp(value: number, min: number, max: number) {
  return Math.min(max, Math.max(min, value));
}

function isEditableTarget(target: EventTarget | null) {
  if (!(target instanceof HTMLElement)) return false;
  const tagName = target.tagName.toLowerCase();
  return tagName === "input" || tagName === "textarea" || target.isContentEditable;
}
