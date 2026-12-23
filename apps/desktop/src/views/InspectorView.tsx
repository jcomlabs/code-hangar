import { FileText, Info, Lock, Sparkles } from "lucide-react";
import { useId, type ReactNode } from "react";
import { aiToolFile } from "../ai-tool-files";
import { ConceptHelp } from "../BeginnerHelp";
import { FILE_INSPECTOR_CONTEXT, type InspectorContextCopy } from "../projectInspector";
import type {
  FilePreview,
  FolderExplanation,
  GitRepoSummary,
  MutationLockInspection,
  NodeRelationships,
  OperationPlan,
  OrphanStatus,
  ProjectSummary,
  RiskReport
} from "../types";
import { SectionTitle, confidenceWord, formatBytes, formatBytesAtLeast, formatOptionalBytes, orphanReferenceSummary, plainConfidenceLabel, previewFileTypeLabel, previewStateHelp, previewStateLabel } from "../ui";
import { CommentsPanel } from "./CommentsPanel";
import { INSPECTOR_NO_FILE_REASON, checkInUseOffReason, inspectorActionHelp } from "../disabledReasons";

/** Comments are kept for files in Code Hangar's list; a file still being added has none yet. */
export const COMMENTS_WAIT_FOR_LIST = "Comments turn on once Code Hangar adds this file to its list. That happens when the project finishes scanning.";
import { fileChangeCapabilityLabel, type CapabilityCheckState } from "../capabilityPresentation";
import { folderClassificationLabel, folderInventoryLabel } from "./project-center/FolderOverviewPane";
import { graphIssueLabel } from "./ProjectHomeViews";

type PlanTarget = { nodeId: number; label: string; kind: string };

/** Said next to links read while some project folders aren't up to date (File links' notice). */
export const INSPECTOR_LINKS_OUT_OF_DATE = "Some project folders aren’t up to date, so these links may be out of date.";

/**
 * One button of Explore this file. While it is off it stays focusable
 * (aria-disabled, not disabled), pressing it does nothing, and its reason is
 * both the status-bar help (on hover and on focus) and its screen-reader
 * description, so keyboard users hear why it is off.
 */
export function InspectorActionButton({
  offReason,
  onActivate,
  help,
  className,
  busy,
  children
}: {
  offReason: string | null;
  onActivate: () => void;
  help: (offReason: string | null) => string;
  className?: string;
  busy?: boolean;
  children: ReactNode;
}) {
  const reasonId = useId();
  return (
    <>
      <button
        type="button"
        className={className || undefined}
        aria-disabled={offReason ? true : undefined}
        aria-describedby={offReason ? reasonId : undefined}
        aria-busy={busy || undefined}
        onClick={() => {
          if (offReason) return;
          onActivate();
        }}
        data-help={help(offReason)}
      >
        {children}
      </button>
      {offReason ? <span id={reasonId} hidden style={{ display: "none" }}>{offReason}</span> : null}
    </>
  );
}

export function InspectorView({
  preview,
  folderExplanation,
  context = FILE_INSPECTOR_CONTEXT,
  gitStatus,
  relationships,
  relationshipsLoading,
  relationshipsMayBeOutOfDate = false,
  previewOrphanStatus,
  advancedMode,
  selectedProject,
  mutationAvailable,
  mutationCapabilityCheck = "ready",
  mutationLockLoading,
  mutationLockInspection,
  duplicateLoading,
  fileOrphanLoading,
  inspectCurrentFileDuplicates,
  evaluateCurrentFileOrphan,
  inspectCurrentFileLock,
  setPlanTargetNode,
  setOperationPlan,
  setRiskReport,
  showReview,
  startCleanupCheck,
  reviewAvailable = true,
  setStatusText,
  openNode,
  explainPanel,
  connectorBuild = false
}: {
  preview: FilePreview | null;
  folderExplanation: FolderExplanation | null;
  context?: InspectorContextCopy;
  gitStatus: GitRepoSummary | null;
  relationships: NodeRelationships | null;
  relationshipsLoading: boolean;
  /** File links found project folders that aren't up to date: these links are as last saved. */
  relationshipsMayBeOutOfDate?: boolean;
  previewOrphanStatus: OrphanStatus | null | undefined;
  advancedMode: boolean;
  selectedProject: ProjectSummary | null;
  mutationAvailable: boolean;
  mutationCapabilityCheck?: CapabilityCheckState;
  mutationLockLoading: boolean;
  mutationLockInspection: MutationLockInspection | null;
  duplicateLoading: boolean;
  fileOrphanLoading: boolean;
  inspectCurrentFileDuplicates: () => void;
  evaluateCurrentFileOrphan: () => void;
  inspectCurrentFileLock: () => void;
  setPlanTargetNode: (target: PlanTarget | null) => void;
  setOperationPlan: (plan: OperationPlan | null) => void;
  setRiskReport: (report: RiskReport | null) => void;
  showReview: () => void;
  /** Starts the read-only cleanup check for this file, like the file menu's Review & clean. */
  startCleanupCheck?: (nodeId: number) => void;
  /** False in Viewer, where no file changes are possible: Review & clean is left out, as in the file menus. */
  reviewAvailable?: boolean;
  setStatusText: (value: string) => void;
  openNode: (nodeId: number, projectId: number) => void;
  explainPanel?: ReactNode;
  /** True only in the AI Connector edition; gates the AI-apps mention in the comments hint. */
  connectorBuild?: boolean;
}) {
  const referenceSummary = orphanReferenceSummary(Boolean(preview), previewOrphanStatus);
  // The files that link here, already loaded with the file (File links, at most
  // 50 rows). Before Check what links here has run, they carry the card on their
  // own, so it never says "Not checked yet" above a list of links.
  const listedLinks = preview && !relationshipsLoading && relationships ? relationships.incoming : [];
  const listedOnly = !previewOrphanStatus && listedLinks.length > 0;
  const listedLinksHeadline = listedLinks.length >= 50
    ? "At least 50 links point here"
    : listedLinks.length === 1 ? "1 link points here" : `${listedLinks.length} links point here`;
  const sectionLabel = !preview && folderExplanation ? "Folder details" : context.sectionLabel;
  return (
    <>
    <section className="pane-section">
      <SectionTitle icon={<Info size={15} />} label={sectionLabel} trailing={preview && sectionLabel === "File details" ? <ConceptHelp concept="fileDetails" /> : undefined} />
      {!preview && !folderExplanation ? (
        <div className="details-empty">
          <FileText size={22} />
          <strong>{context.emptyTitle}</strong>
          <p>{context.emptyBody}</p>
        </div>
      ) : null}
      {preview ? (
        <>
      <dl className="inspector-list">
        {/* "Ready to preview" is noise; any other state (hidden, missing, unsupported) matters. */}
        {preview.state !== "ready" ? (
          <>
            <dt>Status</dt>
            <dd data-help={previewStateHelp(preview.state)}>{previewStateLabel(preview.state)}</dd>
          </>
        ) : null}
        <dt>Path</dt>
        <dd data-help="Where this file is on your PC. Very long path prefixes are left out here.">{preview?.displayPath ?? preview?.path ?? "None"}</dd>
        <dt>File type</dt>
        <dd data-help="Worked out from the file name. Project docs are usually Markdown, JSON or plain text.">{previewFileTypeLabel(preview)}</dd>
        <dt>File size</dt>
        <dd data-help="The file’s size from Code Hangar’s list. Very large files only show their first part.">{formatOptionalBytes(preview?.sizeBytes)}</dd>
      </dl>
      {(() => {
        const tool = aiToolFile(preview?.path);
        if (!tool) return null;
        return (
          <div className="ai-tool-file" data-help="Code Hangar recognised this as a file that steers an AI coding tool, and explains what it does.">
            <h3><Sparkles size={14} /> {tool.tool} · {tool.role}</h3>
            <p>{tool.impact}</p>
            <small className="muted">When it applies: {tool.scope}</small>
          </div>
        );
      })()}
      <details className="inspector-extra metadata-details">
        <summary data-help="Show the headings, links and Git details of this file.">More file and Git details</summary>
        <dl className="inspector-list small">
          <dt>Headings</dt>
          <dd data-help="Headings found in this document.">{preview?.headings.length ?? 0}</dd>
          <dt>Links</dt>
          <dd data-help="Links found in this document. Web links don’t open from here.">{preview?.links.length ?? 0}</dd>
          <dt>Branch</dt>
          <dd data-help="The Git branch, read from the .git folder on this PC. No Git command is run.">{gitStatus?.hasGit ? gitStatus.currentBranch ?? "no branch (detached)" : "No Git"}</dd>
          <dt>Git remote</dt>
          <dd data-help="The remote address saved in this project’s Git settings. Code Hangar never contacts it.">{gitStatus?.originUrl ?? "None"}</dd>
        </dl>
      </details>
      {gitStatus?.metadataError ? <div className="warning"><Lock size={15} />{gitStatus.metadataError}</div> : null}
      {preview?.blockedReason ? <div className="warning"><Lock size={15} />{preview.blockedReason}</div> : null}
      <div className="inspector-actions-panel" data-help="Checks you can run on the open file. Each one only reads, and starts only when you press it.">
        <div className="heading-with-help"><h3>Explore this file</h3><ConceptHelp concept="exploreFile" /></div>
        <div className="inspector-action-grid">
          <InspectorActionButton
            offReason={!preview ? INSPECTOR_NO_FILE_REASON : duplicateLoading ? "Off while Code Hangar looks for duplicates of this file." : null}
            onActivate={() => void inspectCurrentFileDuplicates()}
            help={(offReason) => inspectorActionHelp("Look for other files with the same size and beginning, in Duplicate files. Nothing is removed.", offReason)}
          >
            Find duplicate files
          </InspectorActionButton>
          <InspectorActionButton
            className={fileOrphanLoading ? "is-loading" : ""}
            busy={fileOrphanLoading}
            offReason={!preview ? INSPECTOR_NO_FILE_REASON : fileOrphanLoading ? "Off while Code Hangar checks what links to this file." : null}
            onActivate={() => void evaluateCurrentFileOrphan()}
            help={(offReason) => inspectorActionHelp("Look for other files that link to this one. Finding none doesn’t mean it’s safe to delete.", offReason)}
          >
            {fileOrphanLoading ? "Checking…" : "Check what links here"}
          </InspectorActionButton>
          <InspectorActionButton
            offReason={!preview ? INSPECTOR_NO_FILE_REASON : checkInUseOffReason(mutationAvailable, mutationCapabilityCheck) ?? (mutationLockLoading ? "Off while Code Hangar checks whether a program has this file open." : null)}
            onActivate={() => void inspectCurrentFileLock()}
            help={(offReason) => inspectorActionHelp("See whether another program has this file open. Only in versions of Code Hangar that can back up and move files.", offReason)}
          >
            {mutationLockLoading ? "Checking…" : "Check if in use"}
          </InspectorActionButton>
          {reviewAvailable ? (
            <InspectorActionButton
              offReason={!preview ? INSPECTOR_NO_FILE_REASON : null}
              onActivate={() => {
                if (!preview) return;
                setPlanTargetNode({ nodeId: preview.nodeId, label: preview.displayName, kind: "file" });
                setOperationPlan(null);
                setRiskReport(null);
                showReview();
                // Same as the file menu's Review & clean: the check only reads, so it starts right away.
                if (startCleanupCheck) startCleanupCheck(preview.nodeId);
                else setStatusText(`Review & clean is open for ${preview.displayName}.`);
              }}
              help={(offReason) => inspectorActionHelp("Open Review & clean and check what removing this file would affect. Checking changes nothing.", offReason)}
            >
              Review &amp; clean
            </InspectorActionButton>
          ) : null}
        </div>
        {/* One card for one question: which files link to this one. It says the
            count and lists the files, and Check what links here fills in the rest. */}
        <div className="inspector-reference-summary single" data-help="Which files in this project link to this one. Finding no links doesn’t mean the file is safe to delete.">
          <div className={`reference-status-card ${listedOnly ? "ready" : referenceSummary.tone}`}>
            <div className="heading-with-help"><span>Files that link here</span><ConceptHelp concept="linksHere" /></div>
            {listedOnly ? (
              <>
                <strong>{listedLinksHeadline}</strong>
                <small>Listed when the file opened. Check what links here gives the full count.</small>
                {relationshipsMayBeOutOfDate ? <small className="inspector-links-out-of-date">{INSPECTOR_LINKS_OUT_OF_DATE}</small> : null}
              </>
            ) : (
              <>
                <strong>{referenceSummary.state}</strong>
                {/* Before a check there is no count to give: the state and reason already say so. */}
                {referenceSummary.countLabel !== "not checked yet" && referenceSummary.countLabel !== "not known yet" ? (
                  <small>Links pointing here: {referenceSummary.countLabel} · {referenceSummary.confidenceLabel}</small>
                ) : null}
                <small>{referenceSummary.reason}</small>
              </>
            )}
            {listedLinks.length ? (
              <ul className="relationship-list reference-status-files">
                {listedLinks.map((relationship, index) => (
                  <li key={`in-${index}-${relationship.projectId}:${relationship.nodeId}-${relationship.path}`}>
                    <button type="button" onClick={() => void openNode(relationship.nodeId, relationship.projectId)} data-help={`Open ${relationship.displayName}, which links to this file.`}>
                      <strong>{relationship.displayName}</strong>
                    </button>
                    <span className="relationship-confidence">{plainConfidenceLabel(relationship.confidence, "link")}</span>
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
        </div>
        {advancedMode ? (
        <details className="inspector-extra">
          <summary data-help="Show technical details you rarely need to read the file.">
            Technical details
            {/* The "?" opens its explanation without opening or closing the details. */}
            <span className="summary-help" onClick={(event) => event.preventDefault()}><ConceptHelp concept="technicalDetails" /></span>
          </summary>
          <dl className="inspector-list small">
            <dt>Status</dt>
            <dd data-help={previewStateHelp(preview.state)}>{previewStateLabel(preview.state)}</dd>
            <dt>Project</dt>
            <dd>{selectedProject?.name ?? preview?.projectId ?? "None"}</dd>
            <dt>Node ID</dt>
            <dd>{preview?.nodeId ?? "None"}</dd>
            <dt>Preview limit</dt>
            <dd>{preview ? formatBytes(preview.previewLimitBytes) : "None"}</dd>
            <dt>Cut short</dt>
            <dd>{preview ? (preview.truncated ? "Yes" : "No") : "None"}</dd>
            <dt>Contents shown</dt>
            <dd>{preview ? (preview.wasRevealed ? "Yes, until you close Code Hangar" : "No") : "None"}</dd>
          <dt>System error</dt>
          <dd>{preview?.systemErrorCode ?? "None"}</dd>
          <dt>In use</dt>
          <dd data-help="Only in versions that can back up and move files. Free means the file could be opened for writing; locked means another program probably has it open.">
            {mutationCapabilityCheck !== "ready" ? fileChangeCapabilityLabel(mutationAvailable, mutationCapabilityCheck) : !mutationAvailable ? "not in this version of Code Hangar" : mutationLockInspection ? `${mutationLockInspection.state} · ${mutationLockInspection.path}` : "not checked yet"}
          </dd>
        </dl>
        </details>
        ) : null}
      </div>
        </>
      ) : null}
      {preview && relationshipsLoading ? (
        <div className="relationships-panel" data-help={`Links to and from ${preview.displayName} load after the file opens.`}>
          <div className="heading-with-help"><h3>File links</h3><ConceptHelp concept="connections" /></div>
          <ul className="relationship-list relationship-list-skeleton" aria-hidden="true">
            {Array.from({ length: 3 }).map((_, index) => (
              <li key={`relationship-skeleton-${index}`}>
                <span className="skeleton skeleton-line skeleton-line-label" />
                <span className="skeleton skeleton-line skeleton-line-value" />
              </li>
            ))}
          </ul>
        </div>
      ) : null}
      {preview && !relationshipsLoading && relationships && (relationships.outgoing.length > 0 || relationships.issues.length > 0) ? (
        <div className="relationships-panel" data-help={`Links from ${preview.displayName} to other files, such as Markdown links and workflows that name models. Files that link to it are in Files that link here.`}>
          <div className="heading-with-help"><h3>File links</h3><ConceptHelp concept="connections" /></div>
          {relationships.outgoing.length ? (
            <div className="relationship-group">
              <div className="relationship-group-head">
                <h4>Links from this file</h4>
                <span className="relationship-count-pill">{relationships.outgoing.length}</span>
              </div>
              {relationshipsMayBeOutOfDate ? <p className="muted inspector-links-out-of-date">{INSPECTOR_LINKS_OUT_OF_DATE}</p> : null}
              <ul className="relationship-list">
                {relationships.outgoing.map((relationship) => (
                  <li key={`out-${relationship.projectId}:${relationship.nodeId}-${relationship.path}`}>
                    <button type="button" onClick={() => void openNode(relationship.nodeId, relationship.projectId)} data-help={`Open ${relationship.displayName}, which this file links to.`}>
                      <strong>{relationship.displayName}</strong>
                    </button>
                    <span className="relationship-confidence">{plainConfidenceLabel(relationship.confidence, "link")}</span>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
          {/* Files that link here are listed in the card under Explore this file. */}
          {relationships.issues.length ? (
            <div className="relationship-group relationship-group-review">
              <div className="relationship-group-head">
                {/* Only saved link problems reach a file's issues; possible duplicates and shared caches live in File links' project-wide list. */}
                <h4>Broken or unclear links</h4>
                <span className="relationship-count-pill warn">{relationships.issues.length}</span>
              </div>
              <ul className="relationship-list warning-list">
                {relationships.issues.map((issue) => (
                  <li key={`issue-${issue.kind}-${issue.target}`}>
                    <strong>{issue.target}</strong>
                    <span className="relationship-confidence">{plainConfidenceLabel(issue.confidence, "signal")}</span>
                    <small>{graphIssueLabel(issue.kind)}{issue.evidence ? ` · ${issue.evidence}` : ""}</small>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
        </div>
      ) : null}
      {folderExplanation ? (
        <div className="folder-explanation folder-details" data-help={`What Code Hangar knows about the folder ${folderExplanation.displayName}.`}>
          <dl className="inspector-list small">
            <dt>Path</dt>
            <dd>{folderExplanation.displayPath}</dd>
            <dt>Kind of folder</dt>
            <dd>{folderClassificationLabel(folderExplanation.classification)}</dd>
            <dt>How sure</dt>
            <dd>{confidenceWord(folderExplanation.confidence)}</dd>
            <dt>Items directly inside</dt>
            <dd>{folderExplanation.childCount}</dd>
            <dt>Space on disk</dt>
            <dd>{formatBytesAtLeast(folderExplanation.physicalBytes, folderExplanation.footprintPartial)}</dd>
            <dt>Total file size</dt>
            <dd>{formatBytesAtLeast(folderExplanation.apparentBytes, folderExplanation.footprintPartial)}</dd>
            <dt>Scan</dt>
            <dd>{folderInventoryLabel(folderExplanation)}</dd>
          </dl>
        </div>
      ) : null}
    </section>
    {explainPanel}
    {preview ? (
      <details className="inspector-extra inspector-comments-disclosure">
        <summary data-help={connectorBuild ? "Open your notes on this file. A note written by a connected AI app is always marked as such." : "Open your notes on this file. They stay on this PC."}>
          File comments
          {/* The "?" opens its explanation without opening or closing the comments. */}
          <span className="summary-help" onClick={(event) => event.preventDefault()}><ConceptHelp concept="fileComments" /></span>
        </summary>
        {/* A file Code Hangar hasn't added to its list yet has nowhere to keep a comment. */}
        {preview.nodeId > 0
          ? <CommentsPanel key={`comments:${preview.nodeId}`} nodeId={preview.nodeId} connectorBuild={connectorBuild} />
          : <p className="muted help-copy">{COMMENTS_WAIT_FOR_LIST}</p>}
      </details>
    ) : null}
    </>
  );
}
