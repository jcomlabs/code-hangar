import { renderMarkdownSafe } from "./markdown";
import { privateFileHiddenReason } from "./previewRefresh";
import { documentSearchQueryTerms, prepareDocumentSearchFilters } from "./documentSearch";
import { readVisualAcceptanceState, visualAcceptanceProjectCount } from "./visualAcceptance";
import type { EditingFixtureStore } from "./editingFixtures";

// Browser acceptance runs need the same capability surface as the frontend
// edition under test. Production Tauri builds replace this fixture status with
// the backend's compiled feature list; Local/test fixtures remain core-only.
const connectorAcceptanceFixture = import.meta.env.MODE === "connector";

import type {
  AdapterSummary,
  Comment,
  ContextFile,
  DashboardSummary,
  DocumentSearchResult,
  DuplicateCandidates,
  DuplicateConfirmation,
  ExportResult,
  FilePreview,
  FolderExplanation,
  FolderInvestigation,
  FinalRemoveBatchPreview,
  FinalRemoveBatchStart,
  FinalRemoveBatchStartSummary,
  FinalRemoveBatchStatus,
  FinalRemoveConfirmationToken,
  FinalRemoveObjectDecision,
  FinalRemoveScope,
  InvestigationHandle,
  GitRepoSummary,
  GraphMap,
  LostProjectCandidate,
  LostProjectCandidates,
  MutationActivityLog,
  MutationBackupSummary,
  MutationFinalRemoveSummary,
  MutationLockInspection,
  UnlinkedPreviousVersion,
  UnlinkedPreviousVersionDeleted,
  ProjectVersionsCleanup,
  ProjectVersionsSummary,
  MutationMoveSummary,
  MutationProtectedPreview,
  MutationRecoveryDashboard,
  MutationRestoreSummary,
  MutationRestorableEntries,
  RestorableEntriesScope,
  MutationTokenResult,
  MutationBackupPurpose,
  BackupFolderCheck,
  BackupFolderRefusalCode,
  DeleteCheck,
  DeleteConfirmRequest,
  DeleteGrant,
  DeleteStartRequest,
  DeleteSummary,
  RecycleBinDriveFacts,
  RecycleStatusCount,
  ReviewDeleteDrive,
  ReviewDeleteFailedGroup,
  ReviewDeleteKeptGroup,
  ReviewDeleteKeptReason,
  ReviewDeleteMode,
  NavChildrenPage,
  NavItem,
  NodeRelationship,
  NodeRelationships,
  OperationPlan,
  OrphanCandidate,
  OrphanCandidates,
  OrphanStatus,
  PinnedItem,
  PreviewMode,
  PreviewPolicy,
  InstalledApp,
  ProjectDiscoveryReport,
  ProjectRemovalSummary,
  KeptNote,
  ProjectSummary,
  QuickOpenResult,
  RecentItem,
  RecoverableSummary,
  RecoveryPending,
  RecoveryResolveDecision,
  RecoveryResolveResult,
  RelationshipIssue,
  RiskReport,
  ScanRoot,
  SecurityStatus,
  StartupStatus,
  ProcessResourceUsage,
  SessionChangeSet,
  SessionPreview,
  SystemResourceProfile,
  WatcherStatus,
  ProtectedZone
} from "./types";

interface FixtureFile {
  nodeId: number;
  projectId: number;
  path: string;
  displayName: string;
  body?: string;
  isMarkdown: boolean;
  isContext: boolean;
  isSensitive: boolean;
  protectedLevel?: string | null;
}

let fixtureDiscoverySnapshot: string | null = null;
let fixtureLostProjectPresets = "[]";
const visualAcceptanceState = readVisualAcceptanceState();

let projects: ProjectSummary[] = [
  {
    id: 1,
    name: "Example docs project",
    path: "fixture://markdown-project",
    source: "fixture",
    app: "codex",
    apps: ["codex", "claude"],
    contextCount: 5,
    pinned: true,
    protectedLevel: null,
    scanState: "scanned",
    scanRootId: null
  },
  {
    id: 2,
    name: "Example with private files",
    path: "fixture://sensitive-project",
    source: "fixture",
    contextCount: 1,
    pinned: false,
    protectedLevel: null,
    scanState: "scanned",
    scanRootId: null
  },
  {
    id: 3,
    name: "Example Git project",
    path: "fixture://git-like-project",
    source: "fixture",
    app: "opencode",
    apps: ["opencode", "omp"],
    contextCount: 2,
    pinned: false,
    protectedLevel: null,
    scanState: "scanned",
    scanRootId: null
  }
];

let files: FixtureFile[] = [
  {
    nodeId: 101,
    projectId: 1,
    path: "README.md",
    displayName: "README.md",
    isMarkdown: true,
    isContext: true,
    isSensitive: false,
    body: `# Example docs project

An example project that comes with Code Hangar, so you can try it before adding your own. It isn't a real folder on your PC.

## Project docs

- README files like this one are project docs, so Code Hangar shows them first.
- \`AGENTS.md\` holds instructions for AI tools and is listed before ordinary code files.
- Links to websites, such as [example](https://example.invalid), don't open from here.

## Links to other pages

See [overview](docs/overview.md), [system prompt](prompts/system.md), and [missing note](missing-note.md).`
  },
  {
    nodeId: 102,
    projectId: 1,
    path: "AGENTS.md",
    displayName: "AGENTS.md",
    isMarkdown: true,
    isContext: true,
    isSensitive: false,
    body: `# Instructions for AI tools

This file shows what instructions for AI tools look like in a project.

## Rules

- Only read files; don't change them.
- Don't delete or move files.
- Don't connect to the internet.`
  },
  {
    nodeId: 103,
    projectId: 1,
    path: "docs/overview.md",
    displayName: "overview.md",
    isMarkdown: true,
    isContext: true,
    isSensitive: false,
    body: `# Overview

This project is here to be read. Everything below goes through the same engine
that renders your own files, so what holds here holds there.

<!-- A note to whoever edits this file: the reader hides HTML comments, and the
     **bold** and [link](https://example.invalid/) inside this one are not
     parsed either. If you can read this sentence in the rendered view, that is
     a bug worth reporting. -->

## What the reader will and will not do

| Construct | What happens | Kept local |
| --- | :-- | --: |
| Remote image | blocked, shown as a badge | yes |
| Local image | named, never loaded | yes |
| Script link | kept inert, never clickable | yes |
| Punctuation | left exactly as typed | yes |

## Your text is not rewritten

Run the build with --locked --offline before shipping: two hyphens each, here in
prose, not an em dash. A quotation stays straight: "ship it", and an ellipsis
stays as three dots... exactly as typed. An entity you wrote still resolves:
&copy; 2026.

## Code stays code

\`\`\`bash
# The markers below stay literal, comment syntax included
npm run build -- --locked
echo "<!-- not a comment in here -->"
\`\`\`

## Links and images

A link to another page of this project: [the system prompt](../prompts/system.md).
One that must never become clickable: [do not run](javascript:alert(1)).

![Local diagram](./diagram.png)

![Blocked remote image](https://example.invalid/remote.png)`
  },
  {
    nodeId: 106,
    projectId: 1,
    path: "docs/diagram.png",
    displayName: "diagram.png",
    isMarkdown: false,
    isContext: false,
    isSensitive: false
  },
  {
    nodeId: 107,
    projectId: 1,
    path: "assets/unused.png",
    displayName: "unused.png",
    isMarkdown: false,
    isContext: false,
    isSensitive: false
  },
  {
    nodeId: 108,
    projectId: 1,
    path: "assets/copy-a.dat",
    displayName: "copy-a.dat",
    isMarkdown: false,
    isContext: false,
    isSensitive: false,
    body: "the same bytes in both copies\n".repeat(96)
  },
  {
    nodeId: 109,
    projectId: 1,
    path: "assets/copy-b.dat",
    displayName: "copy-b.dat",
    isMarkdown: false,
    isContext: false,
    isSensitive: false,
    body: "the same bytes in both copies\n".repeat(96)
  },
  {
    nodeId: 104,
    projectId: 1,
    path: "prompts/system.md",
    displayName: "system.md",
    isMarkdown: true,
    isContext: true,
    isSensitive: false,
    // Kept identical to fixtures/markdown-project/prompts/system.md, which the
    // native renderer includes, so the demo project exercises BOTH renderers on
    // the same text: front matter, nesting, tasks, a rule, a quote inside a
    // quote, an ordered list across a gap, a hard break, escapes, a reference.
    body: `---
name: read-only-navigator
description: "The prompt this example project ships, written the way a real one is"
model: local
---

# System Prompt

You are operating in read-only navigation mode.

Never delete, quarantine, restore or execute cleanup actions in this phase.

## What you may do

- Read the files a project offers
  - including the ones nested under a folder
    - and the ones nested under that
- Answer from what is visible, never from what you assume

## What is still open

- [x] Read the project's own documents
- [ ] Explain a file when asked
- [ ] Nothing that writes

---

> Reading is not changing.
> A read-only phase stays read-only even when a change looks obvious.
>
> > And a quoted aside stays inside the quote.

Ordering survives a gap, so step 7 is still step 7:

7. Read
8. Explain

A line ending in a backslash breaks here,\\
and continues on the next line without starting a paragraph. The backslash
spelling is used rather than two trailing spaces because an example must survive
an editor that trims whitespace — which is exactly what happened to it once.

Escapes are literal: \\*not emphasis\\* and \\# not a heading.

See the [project overview][overview] for what this example covers.

[overview]: ../docs/overview.md`
  },
  {
    nodeId: 105,
    projectId: 1,
    path: "package.json",
    displayName: "package.json",
    isMarkdown: false,
    isContext: true,
    isSensitive: false,
    body: '{\n  "name": "example-docs-project",\n  "private": true\n}'
  },
  {
    nodeId: 201,
    projectId: 2,
    path: "README.md",
    displayName: "README.md",
    isMarkdown: true,
    isContext: true,
    isSensitive: false,
    body: "# Example with private files\n\nThis example shows how Code Hangar handles private files, such as passwords or keys. Code Hangar lists their names but hides what's inside.\n\nOpen `.env`, `credentials.json` or `token.json` to see how a hidden file looks."
  },
  {
    nodeId: 202,
    projectId: 2,
    path: ".env",
    displayName: ".env",
    isMarkdown: false,
    isContext: false,
    isSensitive: true,
    protectedLevel: "no_preview",
    body: "SECRET=value"
  },
  {
    nodeId: 203,
    projectId: 2,
    path: "credentials.json",
    displayName: "credentials.json",
    isMarkdown: false,
    isContext: false,
    isSensitive: true,
    protectedLevel: "no_preview",
    body: '{ "apiToken": "fixture-secret" }'
  },
  {
    nodeId: 204,
    projectId: 2,
    path: "token.json",
    displayName: "token.json",
    isMarkdown: false,
    isContext: false,
    isSensitive: true,
    protectedLevel: "no_preview",
    body: '{ "token": "fixture-token" }'
  },
  {
    nodeId: 301,
    projectId: 3,
    path: "README.md",
    displayName: "README.md",
    isMarkdown: true,
    isContext: true,
    isSensitive: false,
    body: "# Example Git project\n\nThis example has a `.git` folder, like a project that uses Git. Code Hangar only reads Git's files on this PC. It never contacts a Git server."
  },
  {
    nodeId: 302,
    projectId: 3,
    path: "AGENTS.md",
    displayName: "AGENTS.md",
    isMarkdown: true,
    isContext: true,
    isSensitive: false,
    body: "# Instructions for AI tools\n\nTreat the `.git` folder as protected: read it, never change it."
  },
  {
    nodeId: 303,
    projectId: 3,
    path: ".git/config",
    displayName: "config",
    isMarkdown: false,
    isContext: false,
    isSensitive: true,
    protectedLevel: "no_preview"
  }
];

if (visualAcceptanceState === "empty") {
  projects = [];
  files = [];
} else if (visualAcceptanceState === "partial") {
  projects = projects.map((project, index) => index === 0 ? { ...project, scanState: "outdated" } : project);
} else if (visualAcceptanceState === "saturated") {
  const generatedProjects = Array.from({ length: visualAcceptanceProjectCount(visualAcceptanceState) }, (_, index): ProjectSummary => {
    const ordinal = String(index + 1).padStart(3, "0");
    return {
      id: 1000 + index,
      name: `Acceptance Project ${ordinal} With A Deliberately Long Workspace Name`,
      path: `fixture://saturated/project-${ordinal}/deeply/nested/workspace`,
      source: "fixture",
      contextCount: 2,
      pinned: index < 8,
      protectedLevel: null,
      scanState: "scanned",
      scanRootId: null
    };
  });
  const generatedFiles = generatedProjects.flatMap((project, index): FixtureFile[] => {
    const nodeBase = 100_000 + index * 10;
    return [
      {
        nodeId: nodeBase,
        projectId: project.id,
        path: "README.md",
        displayName: "README.md",
        isMarkdown: true,
        isContext: true,
        isSensitive: false,
        body: `# ${project.name}\n\nSaturated acceptance fixture.`
      },
      {
        nodeId: nodeBase + 1,
        projectId: project.id,
        path: "AGENTS.md",
        displayName: "AGENTS.md",
        isMarkdown: true,
        isContext: true,
        isSensitive: false,
        body: "# Acceptance context\n\nKeep this fixture local and read-only."
      },
      {
        nodeId: nodeBase + 2,
        projectId: project.id,
        path: `logs/archive-${String(index + 1).padStart(3, "0")}.log`,
        displayName: `archive-${String(index + 1).padStart(3, "0")}.log`,
        isMarkdown: false,
        isContext: false,
        isSensitive: false,
        body: "bounded acceptance log\n".repeat(20)
      },
      {
        nodeId: nodeBase + 3,
        projectId: project.id,
        path: "src/components/very-long-acceptance-component-name.tsx",
        displayName: "very-long-acceptance-component-name.tsx",
        isMarkdown: false,
        isContext: false,
        isSensitive: false,
        body: "export const acceptanceFixture = true;\n"
      }
    ];
  });
  projects = [...projects, ...generatedProjects];
  files = [...files, ...generatedFiles];
}

let recentItems: RecentItem[] = [];
let pinnedItems: PinnedItem[] = projects.length > 0
  ? [{ nodeId: projects[0].id, projectId: null, itemKind: "project", path: projects[0].path, pinnedAt: new Date().toISOString() }]
  : [];
let comments: Comment[] = [];

/** A comment leaves with a project when it is filed under it or sits on the project itself. */
function fixtureCommentBelongsTo(comment: Comment, projectIds: number[]) {
  return projectIds.includes(comment.projectId ?? -1) || projectIds.includes(comment.nodeId);
}
let nextCommentId = 1;
let scanRoots: ScanRoot[] = [];

// Notes kept when a project left the list (the backend's kept_notes), by the
// folder exactly as it was listed. They wait until the same folder is added
// again; nothing deletes them unless the person asks in Settings.
type FixtureKeptNote = KeptNote & { body: string; author: string; source: string };
let keptNotes: FixtureKeptNote[] = [];
let nextKeptNoteId = 1;

function keptNotePreview(text: string): { preview: string; truncated: boolean } {
  const folded = text.split(/\s+/).filter(Boolean).join(" ");
  const chars = Array.from(folded);
  return chars.length > 280 ? { preview: chars.slice(0, 280).join("").trimEnd(), truncated: true } : { preview: folded, truncated: false };
}

/** Keep: move the leaving projects' comments out of sight, by folder and item. Example projects can't be added again, so theirs stay as before. */
function keepFixtureNotes(leaving: ProjectSummary[]) {
  const keptAt = new Date().toISOString();
  for (const project of leaving) {
    if (project.source === "fixture") continue;
    const moving = comments.filter((comment) => fixtureCommentBelongsTo(comment, [project.id]));
    comments = comments.filter((comment) => !moving.includes(comment));
    for (const comment of moving) {
      const itemPath = comment.nodeId === project.id ? "" : files.find((candidate) => candidate.nodeId === comment.nodeId)?.path;
      // A comment on an item the project doesn't list has no place to come back to.
      if (itemPath === undefined) continue;
      keptNotes = [...keptNotes, {
        kind: "comment",
        id: nextKeptNoteId++,
        folderKey: project.path,
        folder: project.path,
        itemPath,
        ...keptNotePreview(comment.body),
        lineStart: null,
        lineEnd: null,
        createdAt: comment.createdAt,
        keptAt,
        reason: "folderNotAdded",
        body: comment.body,
        author: comment.author,
        source: comment.source
      }];
    }
  }
}

/** The same folder is back: notes on the project itself come back at once (the fixture never lists files for an added folder). */
function reattachFixtureNotes(project: ProjectSummary) {
  const back = keptNotes.filter((note) => note.folderKey === project.path && note.itemPath === "");
  keptNotes = keptNotes.filter((note) => !back.includes(note));
  for (const note of back) {
    comments = [...comments, { id: nextCommentId++, nodeId: project.id, projectId: null, body: note.body, author: note.author, source: note.source, createdAt: note.createdAt, updatedAt: note.createdAt }];
  }
}

const adapters: AdapterSummary[] = [
  {
    id: 1,
    name: "generic_markdown_context",
    version: "1.0.0",
    adapterType: "context",
    source: "builtin",
    enabled: true,
    description: "Classifies local Markdown and agent context files without network access."
  },
  {
    id: 2,
    name: "generic_git_project",
    version: "1.0.0",
    adapterType: "project_metadata",
    source: "builtin",
    enabled: true,
    description: "Reads local .git metadata passively and never invokes remote Git commands."
  },
  {
    id: 3,
    name: "generic_model_workflow_assets",
    version: "1.0.0",
    adapterType: "asset_classifier",
    source: "builtin",
    enabled: true,
    description: "Labels common local model, workflow and generated asset files for review."
  }
];

const fixtureFinalRemoveProjects: FinalRemoveBatchPreview["projects"] = [
  {
    groupId: "fixture-markdown-project",
    projectName: "Example docs project",
    originalRoot: "C:\\AI\\Example docs project",
    totalObjects: 3,
    ready: 1,
    needsArchiveV2: 1,
    blocked: 1,
    blockedSubtrees: [{ root: "linked-cache", count: 1, reasonCodes: ["unsupportedReparse"] }]
  },
  {
    groupId: "fixture-git-project",
    projectName: "Example Git project",
    originalRoot: "D:\\AI\\Example Git project",
    totalObjects: 2,
    ready: 1,
    needsArchiveV2: 0,
    blocked: 1,
    blockedSubtrees: [{ root: "shared-model.bin", count: 1, reasonCodes: ["externalHardlink"] }]
  }
];

const fixtureFinalRemoveObjects: FinalRemoveObjectDecision[] = [
  {
    entryId: 101,
    groupId: "fixture-markdown-project",
    topologyGroupId: "fixture-topology-readme",
    relativePath: "README.md",
    kind: "file",
    lifecycle: "held",
    eligibility: "ready",
    reasonCode: "archiveVerified",
    reason: "The safety archive was made and checked, including a test restore.",
    archiveId: "fixture-archive-101",
    objectArchiveState: "objectCompleteVerified",
    heldVolumeId: "fixture-volume-c",
    heldVolumeLabel: "Windows (C:)",
    logicalBytes: 1_240,
    allocatedBytes: 4_096,
    measurement: "exactStreams"
  },
  {
    entryId: 102,
    groupId: "fixture-markdown-project",
    topologyGroupId: "fixture-topology-context",
    relativePath: "AGENTS.md",
    kind: "file",
    lifecycle: "held",
    eligibility: "needsArchiveV2",
    reasonCode: "legacyContentOnly",
    reason: "The legacy backup proves file content, but not every Windows object stream.",
    remediation: "Windows will ask once to finalize and round-trip-verify the v2 archive for this batch.",
    archiveId: "fixture-archive-102",
    objectArchiveState: "contentOnlyLegacy",
    heldVolumeId: "fixture-volume-c",
    heldVolumeLabel: "Windows (C:)",
    logicalBytes: 5_400,
    allocatedBytes: 8_192,
    measurement: "exactStreams"
  },
  {
    entryId: 103,
    groupId: "fixture-markdown-project",
    topologyGroupId: "fixture-topology-reparse",
    relativePath: "linked-cache",
    kind: "directory",
    lifecycle: "held",
    eligibility: "blocked",
    reasonCode: "unsupportedReparse",
    reason: "This reparse point is not supported by object archive v2.",
    remediation: "Leave this subtree held and review the link target manually.",
    objectArchiveState: "none",
    heldVolumeId: "fixture-volume-c",
    heldVolumeLabel: "Windows (C:)",
    logicalBytes: 0,
    allocatedBytes: null,
    measurement: "unknown"
  },
  {
    entryId: 201,
    groupId: "fixture-git-project",
    topologyGroupId: "fixture-topology-build",
    relativePath: "build\\old-output.bin",
    kind: "file",
    lifecycle: "held",
    eligibility: "ready",
    reasonCode: "archiveVerified",
    reason: "The safety archive was made and checked, including a test restore.",
    archiveId: "fixture-archive-201",
    objectArchiveState: "objectCompleteVerified",
    heldVolumeId: "fixture-volume-d",
    heldVolumeLabel: "Projects (D:)",
    logicalBytes: 12_000,
    allocatedBytes: 16_384,
    measurement: "exactStreams"
  },
  {
    entryId: 202,
    groupId: "fixture-git-project",
    topologyGroupId: "fixture-topology-hardlink",
    relativePath: "models\\shared-model.bin",
    kind: "file",
    lifecycle: "held",
    eligibility: "blocked",
    reasonCode: "externalHardlink",
    reason: "Another hardlink to this file object exists outside the held project.",
    remediation: "The complete hardlink topology must be reviewed as one atomic group.",
    objectArchiveState: "pending",
    heldVolumeId: "fixture-volume-d",
    heldVolumeLabel: "Projects (D:)",
    logicalBytes: 24_000,
    allocatedBytes: 24_576,
    measurement: "exactStreams"
  }
];

// Deterministic fixture-only 256-bit-looking values. This intentionally avoids runtime
// crypto while exercising the production wire grammar: `v2:` + 64 lowercase hex for
// preview digests, and 64 lowercase hex for one-shot capability tokens.
function fixtureCanonicalHex(input: string): string {
  let output = "";
  let state = 0x811c9dc5;
  for (let round = 0; round < 8; round += 1) {
    for (let index = 0; index < input.length; index += 1) {
      state ^= input.charCodeAt(index) + round;
      state = Math.imul(state, 0x01000193);
    }
    state ^= round * 0x9e3779b1;
    output += (state >>> 0).toString(16).padStart(8, "0");
  }
  return output;
}

const fixtureFinalRemovePreviews = new Map<string, FinalRemoveBatchPreview>();

function fixtureFinalRemovePreview(scope: FinalRemoveScope): FinalRemoveBatchPreview {
  const selectedGroupIds = scope.kind === "project"
    ? new Set([scope.groupId])
    : scope.kind === "groups"
      ? new Set(scope.groupIds)
      : new Set(fixtureFinalRemoveProjects.map((project) => project.groupId));
  const projects = fixtureFinalRemoveProjects.filter((project) => selectedGroupIds.has(project.groupId));
  const objects = fixtureFinalRemoveObjects.filter((object) => selectedGroupIds.has(object.groupId));
  const eligibleObjects = objects.filter((object) => (
    object.lifecycle === "held" && (object.eligibility === "ready" || object.eligibility === "needsArchiveV2")
  ));
  const volumeIds = new Set(objects.map((object) => object.heldVolumeId));
  const volumes = Array.from(volumeIds).map((volumeId) => {
    const volumeObjects = objects.filter((object) => object.heldVolumeId === volumeId);
    const eligibleVolumeObjects = eligibleObjects.filter((object) => object.heldVolumeId === volumeId);
    const heldAllocatedBytes = volumeObjects.reduce((total, object) => total + (object.allocatedBytes ?? object.logicalBytes), 0);
    const projectedReleaseBytes = eligibleVolumeObjects.reduce((total, object) => total + (object.allocatedBytes ?? object.logicalBytes), 0);
    const hasEstimate = volumeObjects.some((object) => object.measurement !== "exactStreams");
    return {
      volumeId,
      label: volumeObjects[0]?.heldVolumeLabel ?? volumeId,
      alreadyFreedFromSourceBytes: volumeId === "fixture-volume-c" ? 4_096 : 0,
      heldAllocatedBytes,
      projectedReleaseBytes,
      archiveRetainedAllocatedBytes: volumeId === "fixture-volume-c" ? 6_144 : 8_192,
      freeBytesBefore: null,
      freeBytesAfter: null,
      observedDeltaBytes: null,
      quality: hasEstimate ? "estimated" as const : "exactObjectAllocation" as const
    };
  });
  const groupKey = projects.map((project) => project.groupId).sort().join("+") || "empty";
  const previewHex = fixtureCanonicalHex(`preview:${groupKey}`);
  const preview: FinalRemoveBatchPreview = {
    previewId: `fixture-preview:${previewHex}`,
    previewDigest: `v2:${previewHex}`,
    expiresAt: "2099-12-31T23:59:59Z",
    projects,
    objects,
    volumes,
    eligibleTopologyGroupIds: Array.from(new Set(eligibleObjects.map((object) => object.topologyGroupId))),
    requiresElevation: eligibleObjects.some((object) => object.eligibility === "needsArchiveV2"),
    maxDeleteObjects: eligibleObjects.length,
    blockedObjects: objects.filter((object) => object.eligibility === "blocked").length,
    archivesRetained: true
  };
  fixtureFinalRemovePreviews.set(preview.previewId, preview);
  return preview;
}

const fixtureFinalRemoveConfirmations = new Map<string, {
  previewId: string;
  previewDigest: string;
  selectedTopologyGroupIds: string[];
  selectedEntryIds: number[];
}>();
const fixtureFinalRemoveJobs = new Map<string, FinalRemoveBatchStatus>();

// ---------------------------------------------------------------------------
// Review & clean › Delete, rehearsed in the browser (final plan §3). api.ts
// reaches these only in the explicit development-browser acceptance mode
// (?acceptanceMutation=fixture); the desktop app never falls back to them.
// Everything stays in memory. Example projects are never changed: their files
// stay listed, and no result ever says an example project's folder was emptied,
// so a rehearsed delete can't take an example project off the list either.
// ?acceptanceDelete=stopped|failed|outcomeUnknown|putBack picks how a rehearsed
// delete ends (putBack applies to Send to the Recycle Bin only).
// ---------------------------------------------------------------------------

export const REVIEW_DELETE_FIXTURE_OUTCOMES = ["completed", "stopped", "failed", "outcomeUnknown", "putBack"] as const;
export type ReviewDeleteFixtureOutcome = (typeof REVIEW_DELETE_FIXTURE_OUTCOMES)[number];

const REVIEW_DELETE_FIXTURE_TTL_MS = 5 * 60 * 1000;
const FIXTURE_GB = 1024 ** 3;

interface FixtureDeleteFile {
  /** The last path segment: the only part of a path a check or result may show. */
  name: string;
  path: string;
  bytes: number;
  kept: ReviewDeleteKeptReason | null;
}

interface FixtureRecycleItem {
  name: string;
  files: FixtureDeleteFile[];
}

interface FixtureDeletePreview {
  previewId: string;
  digest: string;
  mode: ReviewDeleteMode;
  expiresAtMs: number;
  check: DeleteCheck;
  drive: string;
  readyFiles: FixtureDeleteFile[];
  recycleItems: FixtureRecycleItem[];
  consumed: boolean;
}

// Like the backend, only one reviewed list is outstanding at a time.
let fixtureDeletePreview: FixtureDeletePreview | null = null;
const fixtureDeleteGrants = new Map<string, {
  previewId: string;
  digest: string;
  mode: ReviewDeleteMode;
  count: number;
  expiresAtMs: number;
}>();
const fixtureDeleteBackups = new Map<number, { folder: string; targetFingerprint: string }>();
const fixtureRecycleSends = new Map<number, number>();
let fixtureDeleteSequence = 0;
let fixtureNextDeleteBackupId = 1001;
let fixtureNextDeleteOperationId = 5001;

/** Example projects on a second drive show the Recycle Bin states that refuse a send. */
function fixtureDeleteDrive(projectId: number): string {
  return projectId === 3 ? "D:" : "C:";
}

function fixtureLastSegment(path: string): string {
  const parts = path.split(/[\\/]/u).filter(Boolean);
  return parts.at(-1) ?? path;
}

function fixturePlural(count: number, one: string, many = `${one}s`): string {
  return `${count.toLocaleString("en-US")} ${count === 1 ? one : many}`;
}

/** Sizes the way Windows Explorer shows them (1 KB = 1,024 bytes), like ui.tsx formatBytes. */
function fixtureSize(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let scaled = Math.max(0, bytes);
  let unit = 0;
  while (scaled >= 1024 && unit < units.length - 1) {
    scaled /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${Math.round(scaled)} B` : `${scaled.toFixed(1)} ${units[unit]}`;
}

function fixtureDeleteFiles(plan: OperationPlan, wholeProject = false): FixtureDeleteFile[] {
  const target = plan.target;
  const scope = target.kind === "file" && !wholeProject
    ? files.filter((file) => file.nodeId === target.nodeId)
    : files.filter((file) => file.projectId === target.projectId);
  return scope
    .map((file) => ({
      name: fixtureLastSegment(file.path),
      path: file.path,
      bytes: file.body?.length ?? 0,
      kept: file.isSensitive ? "private" as const : file.protectedLevel ? "protected" as const : null
    }))
    .sort((left, right) => left.path.localeCompare(right.path));
}

function fixtureFolderCount(readyFiles: FixtureDeleteFile[], countRoot: boolean): number {
  // As the real check: the project folder counts too, a single file's check has none.
  const folders = new Set<string>(countRoot && readyFiles.length > 0 ? [""] : []);
  if (!countRoot) return 0;
  for (const file of readyFiles) {
    const parts = file.path.split("/");
    for (let depth = 1; depth < parts.length; depth += 1) {
      folders.add(parts.slice(0, depth).join("/"));
    }
  }
  return folders.size;
}

/**
 * Recycle Bin items are maximal clean subtrees: a folder goes as one item only
 * when every file in it on disk (`onDisk`, the whole project) can be sent; a
 * folder holding anything that stays, or anything outside the reviewed list, is
 * split, and loose files go one by one. The reviewed folder itself is never an item.
 */
function fixtureRecycleItems(
  reviewed: FixtureDeleteFile[],
  sendable: Set<string>,
  onDisk: FixtureDeleteFile[],
  depth = 0
): FixtureRecycleItem[] {
  const items: FixtureRecycleItem[] = [];
  const groups = new Map<string, FixtureDeleteFile[]>();
  for (const file of reviewed) {
    if (!sendable.has(file.path)) continue;
    const parts = file.path.split("/");
    if (parts.length - 1 <= depth) {
      items.push({ name: file.name, files: [file] });
      continue;
    }
    const head = parts.slice(0, depth + 1).join("/");
    groups.set(head, [...(groups.get(head) ?? []), file]);
  }
  for (const [head, group] of groups) {
    const clean = onDisk
      .filter((file) => file.path.startsWith(`${head}/`))
      .every((file) => sendable.has(file.path));
    if (clean) {
      items.push({ name: fixtureLastSegment(head), files: group });
    } else {
      items.push(...fixtureRecycleItems(group, sendable, onDisk, depth + 1));
    }
  }
  return items;
}

/**
 * C: has room. D: has a small Recycle Bin: its largest file is too big on its own,
 * and sending the rest would make Windows empty older items, so the mode is refused.
 */
function fixtureRecycleFacts(drive: string, candidates: FixtureDeleteFile[]): { facts: RecycleBinDriveFacts; tooBig: FixtureDeleteFile[] } {
  if (drive !== "D:" || candidates.length === 0) {
    return { facts: { state: "fits", limitBytes: 37 * FIXTURE_GB, usedBytes: Math.round(1.5 * FIXTURE_GB), olderBytes: null }, tooBig: [] };
  }
  const largest = Math.max(...candidates.map((file) => file.bytes));
  const limitBytes = Math.max(1, largest - 1);
  const tooBig = candidates.filter((file) => file.bytes > limitBytes);
  const remaining = candidates.filter((file) => file.bytes <= limitBytes).reduce((total, file) => total + file.bytes, 0);
  const usedBytes = limitBytes - Math.floor(remaining / 2);
  const olderBytes = Math.max(0, usedBytes + remaining - limitBytes);
  return {
    facts: { state: olderBytes > 0 ? "wouldEmptyOlder" : "fits", limitBytes, usedBytes, olderBytes: olderBytes > 0 ? olderBytes : null },
    tooBig
  };
}

function fixtureRecycleRefusal(drive: ReviewDeleteDrive): string {
  const facts = drive.recycleBin;
  if (facts?.state === "wouldEmptyOlder") {
    return `Sending these would make Windows empty about ${fixtureSize(facts.olderBytes ?? 0)} of older items from your Recycle Bin, so Code Hangar won't send them. Empty the Recycle Bin yourself first, or choose another way.`;
  }
  return `Code Hangar won't send these files to the Recycle Bin on ${drive.drive}. Nothing was sent.`;
}

function fixtureKeptGroups(keptFiles: FixtureDeleteFile[]): ReviewDeleteKeptGroup[] {
  const groups = new Map<ReviewDeleteKeptReason, FixtureDeleteFile[]>();
  for (const file of keptFiles) {
    if (!file.kept) continue;
    groups.set(file.kept, [...(groups.get(file.kept) ?? []), file]);
  }
  return Array.from(groups, ([reason, group]) => ({
    reason,
    count: group.length,
    examples: group.slice(0, 8).map((file) => file.name)
  }));
}

function fixtureDeleteBlocker(plan: OperationPlan): DeleteCheck["blocker"] {
  const links = plan.items.filter((item) => item.itemKind === "symlink" || item.itemKind === "junction").length;
  const cloud = plan.items.filter((item) => item.itemKind === "cloudPlaceholder").length;
  if (plan.planStale) {
    return { code: "outOfDate", message: "Files changed since the cleanup check. Press Check again. Nothing was deleted." };
  }
  if (!plan.relationshipEvidenceComplete) {
    return { code: "linkCheckRunning", message: "Wait for the link check to finish." };
  }
  if (plan.partialFootprint) {
    return { code: "notFullyScanned", message: "Some folders weren't fully scanned. Re-scan the project, then press Check again." };
  }
  if (links > 0 || cloud > 0) {
    const parts = [
      links > 0 ? fixturePlural(links, "link") : null,
      cloud > 0 ? fixturePlural(cloud, "online-only file") : null
    ].filter(Boolean).join(" and ");
    return { code: "linksOrCloud", message: `Code Hangar won't delete this list: it contains ${parts}. Nothing changed.` };
  }
  return null;
}

function fixtureDeleteCheck(plan: OperationPlan, mode: ReviewDeleteMode, backupId: number | null): DeleteCheck {
  const drive = fixtureDeleteDrive(plan.target.projectId);
  const blocker = fixtureDeleteBlocker(plan);
  if (blocker) {
    // Nothing is stored and no count is shown for a list that can't be deleted.
    return {
      mode,
      needsBackup: false,
      ready: { files: 0, folders: 0, bytes: 0, items: 0 },
      kept: [],
      drives: [],
      folderWouldEmpty: false,
      blocker
    };
  }
  const all = fixtureDeleteFiles(plan);
  const deletable = all.filter((file) => file.kept === null);
  const recycle = fixtureRecycleFacts(drive, deletable);
  const tooBig = new Set(recycle.tooBig.map((file) => file.path));
  const keptFiles = [
    ...all.filter((file) => file.kept !== null),
    ...(mode === "recycleBin" ? recycle.tooBig.map((file) => ({ ...file, kept: "tooBigForRecycleBin" as const })) : [])
  ];
  const readyFiles = mode === "recycleBin" ? deletable.filter((file) => !tooBig.has(file.path)) : deletable;
  const recycleItems = fixtureRecycleItems(all, new Set(readyFiles.map((file) => file.path)), fixtureDeleteFiles(plan, true));
  const bytes = readyFiles.reduce((total, file) => total + file.bytes, 0);
  let backup: DeleteCheck["backup"] = null;
  if (mode === "backupThenDelete" && backupId != null) {
    const record = fixtureDeleteBackups.get(backupId);
    if (!record || record.targetFingerprint !== plan.targetFingerprint) {
      throw new Error("That backup wasn't made for this cleanup check. Nothing was deleted.");
    }
    backup = { id: backupId, folder: record.folder, coveredFiles: readyFiles.length };
  }
  const check: DeleteCheck = {
    mode,
    needsBackup: mode === "backupThenDelete" && backup === null,
    ready: {
      files: readyFiles.length,
      folders: fixtureFolderCount(readyFiles, plan.target.kind !== "file"),
      bytes,
      items: mode === "recycleBin" ? recycleItems.length : readyFiles.length
    },
    kept: fixtureKeptGroups(keptFiles),
    drives: [{ drive, freedBytes: mode === "recycleBin" ? 0 : bytes, recycleBin: recycle.facts }],
    // Example projects aren't real folders, so none of them ever ends up empty.
    folderWouldEmpty: false,
    backup,
    blocker: null
  };
  if (check.needsBackup) return check;
  fixtureDeleteSequence += 1;
  const digest = `v2:${fixtureCanonicalHex(`review-delete:${mode}:${plan.target.nodeId}:${plan.targetFingerprint}:${backupId ?? "-"}:${readyFiles.map((file) => `${file.path}:${file.bytes}`).join("|")}`)}`;
  const previewId = `fixture-review-delete:${fixtureCanonicalHex(`preview:${digest}:${fixtureDeleteSequence}`)}`;
  const expiresAtMs = Date.now() + REVIEW_DELETE_FIXTURE_TTL_MS;
  check.previewId = previewId;
  check.digest = digest;
  check.expiresAt = new Date(expiresAtMs).toISOString();
  // The stored review is a copy, so nothing the screen does to its result can change it.
  const stored = JSON.parse(JSON.stringify(check)) as DeleteCheck;
  fixtureDeletePreview = { previewId, digest, mode, expiresAtMs, check: stored, drive, readyFiles, recycleItems, consumed: false };
  return check;
}

function fixtureDeleteConfirm(request: DeleteConfirmRequest): DeleteGrant {
  const preview = fixtureDeletePreview;
  if (!preview || preview.consumed || preview.previewId !== request.previewId || preview.digest !== request.digest) {
    throw new Error("This check is no longer valid. Press Check again. Nothing was deleted.");
  }
  if (Date.now() > preview.expiresAtMs) {
    throw new Error("This check is more than 5 minutes old. Nothing was deleted.");
  }
  if (request.mode !== preview.mode) {
    throw new Error("This check was made for another way of deleting. Press Check again. Nothing was deleted.");
  }
  if (preview.mode === "noBackup" && request.acknowledged !== true) {
    throw new Error("Tick the box to confirm you understand these files can't be recovered. Nothing was deleted.");
  }
  if (preview.check.ready.files === 0) {
    throw new Error("Nothing here can be deleted: every item stays in the project.");
  }
  if (!Number.isInteger(request.shownCount) || request.shownCount !== preview.check.ready.files) {
    throw new Error(`The files changed: now ${fixturePlural(preview.check.ready.files, "file")}. Nothing was deleted.`);
  }
  if (preview.mode === "backupThenDelete" && !preview.check.backup) {
    throw new Error("Back up the files first. Nothing was deleted.");
  }
  if (preview.mode === "recycleBin") {
    const refused = preview.check.drives.find((drive) => drive.recycleBin?.state !== "fits");
    if (refused) throw new Error(fixtureRecycleRefusal(refused));
  }
  fixtureDeleteSequence += 1;
  const grant = fixtureCanonicalHex(`grant:${preview.previewId}:${preview.mode}:${fixtureDeleteSequence}`);
  const expiresAtMs = Date.now() + REVIEW_DELETE_FIXTURE_TTL_MS;
  fixtureDeleteGrants.set(grant, {
    previewId: preview.previewId,
    digest: preview.digest,
    mode: preview.mode,
    count: preview.check.ready.files,
    expiresAtMs
  });
  return { grant, expiresAt: new Date(expiresAtMs).toISOString() };
}

function fixtureDeleteOutcome(): ReviewDeleteFixtureOutcome {
  if (!import.meta.env.DEV || typeof window === "undefined") return "completed";
  const requested = new URLSearchParams(window.location?.search ?? "").get("acceptanceDelete") ?? "";
  return (REVIEW_DELETE_FIXTURE_OUTCOMES as readonly string[]).includes(requested)
    ? requested as ReviewDeleteFixtureOutcome
    : "completed";
}

function fixtureDeleteSummary(preview: FixtureDeletePreview, outcome: ReviewDeleteFixtureOutcome): DeleteSummary {
  const recycle = preview.mode === "recycleBin";
  const units: FixtureRecycleItem[] = recycle
    ? preview.recycleItems
    : preview.readyFiles.map((file) => ({ name: file.name, files: [file] }));
  let reached = units.length;
  let failed: ReviewDeleteFailedGroup[] = [];
  let putBack: DeleteSummary["putBack"] = null;
  if (outcome === "stopped" || outcome === "outcomeUnknown") {
    reached = Math.floor(units.length / 2);
  } else if (outcome === "failed" && units.length > 0) {
    reached = units.length - 1;
    const stayed = units[units.length - 1].files;
    failed = [{ reason: "inUse", count: stayed.length, examples: stayed.slice(0, 8).map((file) => file.name) }];
  } else if (outcome === "putBack" && recycle && units.length > 0) {
    reached = Math.floor(units.length / 2);
    putBack = { item: units[reached].name, count: units[reached].files.length };
  }
  const done = units.slice(0, reached).flatMap((unit) => unit.files);
  const doneBytes = done.reduce((total, file) => total + file.bytes, 0);
  const operationId = fixtureNextDeleteOperationId;
  fixtureNextDeleteOperationId += 1;
  if (recycle) fixtureRecycleSends.set(operationId, reached);
  return {
    operationId,
    mode: preview.mode,
    doneFiles: done.length,
    doneBytes,
    recycleItems: recycle ? reached : null,
    kept: preview.check.kept.map((group) => ({ ...group, examples: [...group.examples] })),
    failed,
    stopped: outcome === "stopped",
    outcomeUnknown: outcome === "outcomeUnknown",
    // Example projects are never emptied or taken off the list by a rehearsal.
    folderEmpty: false,
    folderRemoved: false,
    // Nothing is freed by a send until the Recycle Bin is emptied.
    freedByDrive: recycle ? [] : [{ drive: preview.drive, freedBytes: doneBytes }],
    backup: preview.check.backup ? { id: preview.check.backup.id, folder: preview.check.backup.folder } : null,
    putBack
  };
}

function fixtureDeleteStart(request: DeleteStartRequest): DeleteSummary {
  const grant = fixtureDeleteGrants.get(request.grant);
  // A grant is single use: it is spent by this attempt even when it is refused.
  fixtureDeleteGrants.delete(request.grant);
  if (!grant
    || grant.previewId !== request.previewId
    || grant.digest !== request.digest
    || grant.mode !== request.mode
    || Date.now() > grant.expiresAtMs) {
    throw new Error("This confirmation is missing, expired or for another list. Nothing was deleted.");
  }
  const preview = fixtureDeletePreview;
  if (!preview || preview.consumed || preview.previewId !== grant.previewId || preview.digest !== grant.digest) {
    throw new Error("This check was already used or replaced. Press Check again. Nothing was deleted.");
  }
  preview.consumed = true;
  return fixtureDeleteSummary(preview, fixtureDeleteOutcome());
}

const FIXTURE_BACKUP_FREE_BYTES: Record<string, number> = {
  "C:": 120 * FIXTURE_GB,
  "D:": 400 * FIXTURE_GB,
  // A nearly full drive, to rehearse the low-space refusal.
  "E:": 1_024
};

function fixtureBackupFolderCheck(plan: OperationPlan, destination: string): BackupFolderCheck {
  const trimmed = destination.trim();
  const letter = /^([A-Za-z]):/u.exec(trimmed)?.[1];
  const drive = letter ? `${letter.toUpperCase()}:` : "";
  const project = projects.find((candidate) => candidate.id === plan.target.projectId);
  const neededBytes = fixtureDeleteFiles(plan)
    .filter((file) => file.kept === null)
    .reduce((total, file) => total + file.bytes, 0);
  const freeBytes = FIXTURE_BACKUP_FREE_BYTES[drive] ?? 50 * FIXTURE_GB;
  const normalized = trimmed.replace(/\\/gu, "/").replace(/\/+$/u, "").toLowerCase();
  const root = (project?.path ?? plan.target.path).replace(/\\/gu, "/").replace(/\/+$/u, "").toLowerCase();
  const protectedPlace = /^[a-z]:\/(windows|program files \(x86\)|program files)(\/|$)/u.exec(normalized);
  let refusal: { code: BackupFolderRefusalCode; message: string } | null = null;
  if (normalized === root || normalized.startsWith(`${root}/`)) {
    refusal = {
      code: "insideProject",
      message: `This folder is inside ${project?.name ?? plan.target.displayName}, so the backup would be deleted with it. Pick a folder outside the project.`
    };
  } else if (protectedPlace) {
    refusal = {
      code: "protectedPlace",
      message: `Code Hangar doesn't put backups in ${trimmed.slice(0, protectedPlace[0].replace(/\/$/u, "").length)}. Pick another folder.`
    };
  } else if (freeBytes < neededBytes) {
    refusal = {
      code: "notEnoughSpace",
      message: `${drive || "That drive"} has ${fixtureSize(freeBytes)} free, and the backup needs about ${fixtureSize(neededBytes)}. Pick another folder.`
    };
  }
  return {
    ok: refusal === null,
    sameDrive: drive !== "" && drive === fixtureDeleteDrive(plan.target.projectId),
    drive,
    freeBytes,
    neededBytes,
    refusal
  };
}

// Deliberately independent of the immutable index: only preview/edit source bodies
// vary during browser editing rehearsal. Protected entries cannot get overrides.
const editingBodyOverrides = new Map<number, string>();
const fixtureBody = (file: FixtureFile) => editingBodyOverrides.get(file.nodeId) ?? file.body;

function editableFixtureFile(nodeId: number) {
  if (!import.meta.env.DEV || typeof window === "undefined" || window.__TAURI_INTERNALS__
    || new URLSearchParams(window.location.search).get("acceptanceMutation") !== "fixture") {
    throw new Error("Synthetic editing requires the explicit development-browser acceptance fixture.");
  }
  const file = files.find((candidate) => candidate.nodeId === nodeId);
  const project = file && projects.find((candidate) => candidate.id === file.projectId);
  if (!file || !project || project.source !== "fixture" || !project.path.startsWith("fixture://")) throw new Error("Synthetic editing accepts only existing fixture files.");
  if (file.isSensitive || file.protectedLevel || isStrongProtectedFixturePath(file.path)) throw new Error("Protected or sensitive fixtures cannot be edited.");
  if (fixtureBody(file) === undefined) throw new Error("Synthetic file has no editable text.");
  return file;
}

export const fixtureEditingStore: EditingFixtureStore = {
  read(nodeId) {
    const file = editableFixtureFile(nodeId);
    return { nodeId, projectId: file.projectId, path: file.path, body: fixtureBody(file)! };
  },
  replace(nodeId, expectedBody, body) {
    const file = editableFixtureFile(nodeId);
    if (fixtureBody(file) !== expectedBody) throw new Error("Synthetic file changed before apply. Nothing was overwritten.");
    editingBodyOverrides.set(nodeId, body);
  }
};

export const fixtureApi = {
  async startupStatus(): Promise<StartupStatus> {
    return {
      state: "ready",
      message: "The example projects are ready.",
      elapsedMs: 0,
      dbOpenMs: 0
    };
  },

  async systemResourceProfile(): Promise<SystemResourceProfile> {
    return {
      logicalCpuCount: 8,
      totalMemoryBytes: 16 * 1024 * 1024 * 1024,
      availableMemoryBytes: 8 * 1024 * 1024 * 1024,
      gpuAcceleration: "Not used. Scans and text work use the processor and the disk.",
      dedicatedVramBytes: null,
      plans: [
        {
          mode: "balanced",
          label: "Balanced",
          cpuThreads: 1,
          processPriority: "normal Windows priority",
          scanBatchSize: 2000,
          memoryBudgetBytes: 512 * 1024 * 1024,
          notes: ["Uses a small part of your processor for new scans.", "Keeps a normal Windows priority, so your PC stays responsive."]
        },
        {
          mode: "priority",
          label: "Faster",
          cpuThreads: 7,
          processPriority: "raised Windows priority, only while a heavy task runs",
          scanBatchSize: 12000,
          memoryBudgetBytes: 2 * 1024 * 1024 * 1024,
          notes: ["Uses about three quarters of your processor for scans.", "Raises Windows priority only while a heavy task runs."]
        },
        {
          mode: "max",
          label: "Maximum (uses all CPU)",
          cpuThreads: 8,
          processPriority: "raised Windows priority, only while a heavy task runs",
          scanBatchSize: 20000,
          memoryBudgetBytes: 4 * 1024 * 1024 * 1024,
          notes: ["Uses all of your processor for scans started after you choose it.", "Raises Windows priority only while the heavy task runs; the rest of the time it stays normal."]
        }
      ]
    };
  },

  async sessionPreview(path: string, reveal = false, options?: { maxBytes?: number; loadFull?: boolean }): Promise<SessionPreview> {
    const name = path.split(/[\\/]/).pop() ?? path;
    const secret = reveal ? "api_key=sk-EXAMPLE-made-up-0000" : "api_key=«redacted»";
    const conversation = exampleConversation(path);
    // A real Claude or ChatGPT session is JSONL — one message per line — so a
    // whole answer, lists and code blocks and all, is ONE turn. Plain text falls
    // back to blank-line blocks, which would cut every list in half. The fixture
    // uses the real shape for the two apps that have it, so the demo shows a
    // transcript the way the desktop build does rather than a flat paragraph.
    if (/\.jsonl?$/i.test(name)) {
      const answer = [
        "Here is what I changed, and why.",
        "",
        "## What changed",
        "",
        ...(conversation?.answerLines ?? ["- Nothing yet: this example conversation only answered a question"]),
        "",
        "## Still open",
        "",
        "- [x] the change you asked for",
        "- [ ] anything you want to check yourself",
        "",
        "---",
        "",
        "> Nothing in this view writes to disk.",
        "",
        "```ts",
        "const rendered = renderMarkdownSafe(source);",
        "```",
        "",
        `Run it with --offline. Referenced path: C:/Work/CodeHangar`,
        `Masked secret: ${secret}`,
        "",
        "See [the guide](docs/guide.md) — inert here, because a transcript is read-only."
      ].join("\n");
      return {
        path,
        displayName: name,
        sessionKind: conversation?.sessionKind ?? "Example",
        sizeBytes: 4096,
        previewLimitBytes: options?.loadFull ? 4096 : Math.min(4096, options?.maxBytes ?? 4096),
        truncated: false,
        sourceTruncated: false,
        redactedCount: 1,
        revealed: reveal,
        text: [
          JSON.stringify({ role: "user", content: conversation?.request ?? "What did you change, and what is left?" }),
          JSON.stringify({ role: "assistant", content: answer })
        ].join("\n")
      };
    }
    return {
      path,
      displayName: name,
      sessionKind: conversation?.sessionKind ?? "Example",
      sizeBytes: 4096,
      previewLimitBytes: options?.loadFull ? 4096 : Math.min(4096, options?.maxBytes ?? 4096),
      truncated: false,
      sourceTruncated: false,
      redactedCount: 1,
      revealed: reveal,
      text:
        `# ${conversation?.title ?? "Example conversation"}\n\nYou asked: ${conversation?.request ?? "What did you change, and what is left?"}\n\n` +
        `This is a made-up example conversation. In the Code Hangar app this shows the real conversation, with secrets hidden.\n` +
        `Example referenced path: C:/Work/CodeHangar\n` +
        `Example masked secret: ${secret}\n`
    };
  },

  async sessionChangeSet(path: string): Promise<SessionChangeSet> {
    return exampleConversationChangeSet(path);
  },

  async projectGitChangeSet(projectId: number): Promise<SessionChangeSet> {
    return exampleGitChangeSet(projectId);
  },

  async projectRecap(projectId: number, sessionPaths: string[]): Promise<SessionChangeSet> {
    return exampleProjectRecap(projectId, sessionPaths);
  },

  async processResourceUsage(): Promise<ProcessResourceUsage> {
    const cpuPercent = Math.round((6 + Math.random() * 10) * 10) / 10;
    const workingSet = Math.round((180 + Math.random() * 40) * 1024 * 1024);
    return {
      cpuPercent,
      logicalCpuCount: 8,
      memoryWorkingSetBytes: workingSet,
      memoryPrivateBytes: workingSet + 48 * 1024 * 1024,
      totalMemoryBytes: 16 * 1024 * 1024 * 1024,
      availableMemoryBytes: 8 * 1024 * 1024 * 1024,
      gpuSummary: "Code Hangar doesn't use the graphics card. Scans and text work use the processor and the disk.",
      gpuUsagePercent: null,
      sampled: true
    };
  },

  async watcherStatus(focusedProjectId?: number | null, currentNodeId?: number | null): Promise<WatcherStatus> {
    return {
      generatedAtMs: Date.now(),
      pollIntervalMs: 30000,
      debounceMs: 1500,
      staleProjects: 0,
      changedProjects: 0,
      projects: projects.map((project) => ({
        projectId: project.id,
        scanRootId: project.scanRootId ?? 0,
        name: project.name,
        path: project.path,
        state: "clean",
        reason: "Example data in the browser preview doesn't change.",
        lastScannedAt: null,
        rootModifiedAt: null
      })),
      focused: focusedProjectId ? {
        projectId: focusedProjectId,
        state: "clean",
        changedContextFiles: 0,
        currentNode: currentNodeId ? {
          nodeId: currentNodeId,
          path: files.find((file) => file.nodeId === currentNodeId)?.path ?? "example",
          displayName: files.find((file) => file.nodeId === currentNodeId)?.displayName ?? "This example file",
          state: "clean",
          isMarkdown: true,
          isContext: true,
          storedMtime: null,
          liveMtime: null,
          storedSize: null,
          liveSize: null
        } : null,
        message: "Example data in the browser preview doesn't change."
      } : null,
      message: "The example projects haven't changed. Example data in the browser preview doesn't change."
    };
  },

  async projectsList(): Promise<ProjectSummary[]> {
    const pinnedProjectIds = new Set(pinnedItems.filter((item) => item.itemKind === "project").map((item) => item.nodeId));
    return projects.map((project) => ({ ...project, pinned: pinnedProjectIds.has(project.id) }));
  },

  async projectGet(projectId: number): Promise<ProjectSummary | null> {
    return projects.find((project) => project.id === projectId) ?? null;
  },

  async projectNavTree(projectId: number): Promise<NavItem[]> {
    return buildTree(files.filter((file) => file.projectId === projectId).map(fileToNavItem));
  },

  async projectNavChildren(projectId: number, parentNavId: number | null = null, limit = 200, offset = 0): Promise<NavChildrenPage> {
    const tree = buildTree(files.filter((file) => file.projectId === projectId).map(fileToNavItem));
    const parent = parentNavId === null ? null : findNavItem(tree, parentNavId);
    const children = parentNavId === null ? tree : parent?.children ?? [];
    const items = children.slice(offset, offset + limit).map(stripChildren);
    return {
      items,
      total: children.length,
      hasMore: offset + items.length < children.length
    };
  },

  async projectNavPath(projectId: number, nodeId: number): Promise<NavItem[]> {
    return findNavPath(buildTree(files.filter((file) => file.projectId === projectId).map(fileToNavItem)), nodeId);
  },

  async projectGitStatus(projectId: number): Promise<GitRepoSummary> {
    if (projectId === 3) {
      return {
        projectId,
        hasGit: true,
        currentBranch: "main",
        headRef: "ref: refs/heads/main",
        originUrl: "https://example.invalid/passive-only.git",
        metadataError: null
      };
    }
    return { projectId, hasGit: false, currentBranch: null, headRef: null, originUrl: null, metadataError: null };
  },

  async investigateFolder(path: string): Promise<InvestigationHandle> {
    return { rootId: 9000, jobId: "fixture-investigate", path };
  },

  async investigationReport(rootId: number): Promise<FolderInvestigation> {
    return {
      rootId,
      rootNodeId: null,
      path: "fixture://investigated",
      explanation: null,
      owners: [],
      isOrphan: true,
      fileCount: 0,
      totalBytes: 0,
      hasGit: false
    };
  },

  async folderExplanation(navId: number): Promise<FolderExplanation | null> {
    const tree = buildTree(files.map(fileToNavItem));
    const item = findNavItem(tree, navId);
    if (!item) return null;
    const classification = item.itemKind === "directory"
      ? item.displayName === "docs"
        ? "documentation-context"
        : item.displayName === "prompts"
          ? "documentation-context"
          : item.displayName === ".git"
            ? "source-control-metadata"
            : "unknown"
      : "file";
    const confidence = classification === "unknown" ? "unknown" : classification === "file" ? "high" : "medium";
    return {
      navId: item.id,
      projectId: item.projectId,
      displayPath: item.displayPath,
      displayName: item.displayName,
      itemKind: item.itemKind,
      classification,
      confidence,
      summary: classification === "unknown"
        ? "Code Hangar can't tell what this folder is for."
        : item.itemKind === "directory"
          ? "This example folder likely holds project docs or Git's own files."
          : "This is a file, not a folder.",
      signals: classification === "unknown" || classification === "file" ? [] : [`Folders named “${item.displayName}” usually hold this.`],
      caveats: classification === "unknown" ? ["Code Hangar can't tell what this folder is for."] : [],
      childCount: item.childCount,
      apparentBytes: item.aggregateApparentBytes,
      allocatedBytes: item.aggregateAllocatedBytes,
      physicalBytes: item.aggregatePhysicalBytes,
      footprintPartial: item.aggregateBytesPartial,
      protectedLevel: item.protectedLevel,
      fullyScanned: item.fullyScanned,
      scanError: item.scanError
    };
  },

  async dashboardSummary(includeFixtureProjects = true): Promise<DashboardSummary> {
    const visibleProjects = includeFixtureProjects
      ? projects
      : projects.filter((project) => project.source !== "fixture");
    const visibleProjectIds = new Set(visibleProjects.map((project) => project.id));
    const visibleFiles = files.filter((file) => visibleProjectIds.has(file.projectId));
    const sensitiveFiles = visibleFiles.filter((file) => file.isSensitive).length;
    const protectedFiles = visibleFiles.filter((file) => file.protectedLevel).length;
    return {
      totalProjects: visibleProjects.length,
      totalItems: visibleFiles.length,
      contextFiles: visibleFiles.filter((file) => file.isContext).length,
      indexedDocuments: visibleFiles.filter((file) => file.body && !file.isSensitive && !file.protectedLevel).length,
      nonIndexedItems: visibleFiles.filter((file) => !file.body || file.isSensitive || file.protectedLevel).length,
      partialItems: visualAcceptanceState === "partial" ? Math.max(1, visibleFiles.length) : 0,
      gitProjects: visibleProjects.some((project) => project.id === 3) ? 1 : 0,
      sensitiveFiles,
      protectedFiles,
      scanRoots: scanRoots.filter((root) => root.enabled && visibleProjects.some((project) => project.path === root.path)).length,
      largestProjects: visibleProjects.map((project) => {
        const apparentBytes = visibleFiles
          .filter((file) => file.projectId === project.id)
          .reduce((total, file) => total + (file.body?.length ?? 0), 0);
        return {
          projectId: project.id,
          name: project.name,
          path: project.path,
          apparentBytes,
          allocatedBytes: null,
          physicalBytes: apparentBytes,
          footprintPartial: visualAcceptanceState === "partial" && project.id === projects[0]?.id
        };
      }).sort((left, right) => right.apparentBytes - left.apparentBytes).slice(0, 5),
      staleOrDirty: "Nothing to re-check on disk yet (only example projects, or files without size and date details).",
      adaptersNeedingReview: 0
    };
  },

  async adaptersList(): Promise<AdapterSummary[]> {
    return adapters;
  },

  async projectContextFiles(projectId: number): Promise<ContextFile[]> {
    return files
      .filter((file) => file.projectId === projectId && file.isContext)
      .sort((left, right) => contextRankFor(left.path, left.displayName) - contextRankFor(right.path, right.displayName) || priorityFor(left.path) - priorityFor(right.path) || left.displayName.localeCompare(right.displayName))
      .map((file) => ({
        navId: file.nodeId,
        nodeId: file.nodeId,
        projectId: file.projectId,
        path: file.path,
        displayName: file.displayName,
        priority: priorityFor(file.path),
        contextRank: contextRankFor(file.path, file.displayName),
        contextGroup: contextMetadataFor(file.path, file.displayName).group,
        recommendationReason: contextMetadataFor(file.path, file.displayName).reason,
        recommended: contextRankFor(file.path, file.displayName) < 60,
        isSensitive: file.isSensitive,
        protectedLevel: file.protectedLevel
      }));
  },

  async filePreview(nodeId: number, mode: PreviewMode, recordRecent = true, policy?: PreviewPolicy, projectId?: number | null): Promise<FilePreview> {
    const file = files.find((candidate) => candidate.nodeId === nodeId && (projectId == null || candidate.projectId === projectId));
    if (!file) {
      return blockedPreview(nodeId, 0, "", "Missing file", mode, "This file isn't in the example project.", "missing");
    }
    if (recordRecent) {
      recentItems = [{ nodeId, projectId: file.projectId, itemKind: "file", path: file.path, openedAt: new Date().toISOString() }, ...recentItems.filter((item) => item.nodeId !== nodeId)].slice(0, 20);
    }
    const strongProtected = isStrongProtectedFixturePath(file.path);
    // Auto-preview only layers on top of the explicit reveal consent; on its own it
    // never exposes sensitive or protected content. Mirrors hangar-db file_preview_internal.
    const relaxedPreview = Boolean(policy?.relaxNonStrongProtectedPreview && policy?.allowSensitiveReveal && (file.isSensitive || file.protectedLevel) && !strongProtected);
    if ((file.isSensitive || file.protectedLevel) && !relaxedPreview) {
      const reason = strongProtected ? NEVER_SHOWN_REASON : privateFileHiddenReason(Boolean(policy?.allowSensitiveReveal));
      return blockedPreview(nodeId, file.projectId, file.path, file.displayName, mode, reason, "blocked");
    }
    const body = fixtureBody(file);
    if (body === undefined) {
      return blockedPreview(nodeId, file.projectId, file.path, file.displayName, mode, "This example file has no contents to show.", "unsupported");
    }
    const rendered = renderMarkdownSafe(body);
    return {
      nodeId,
      projectId: file.projectId,
      path: file.path,
      displayPath: file.path,
      displayName: file.displayName,
      mode,
      state: "ready",
      fileKind: file.isMarkdown || file.isContext ? "markdown" : "text",
      sizeBytes: new TextEncoder().encode(body).length,
      truncated: false,
      previewLimitBytes: 2 * 1024 * 1024,
      systemErrorCode: null,
      wasRevealed: relaxedPreview,
      source: mode === "source" ? body : null,
      renderedHtml: mode === "rendered" ? (file.isMarkdown || file.isContext ? rendered.html : `<pre><code>${escapeForPre(body)}</code></pre>`) : null,
      blockedReason: null,
      headings: rendered.headings,
      links: rendered.links
    };
  },

  async fileReveal(nodeId: number, mode: PreviewMode, policy?: PreviewPolicy, projectId?: number | null): Promise<FilePreview> {
    const file = files.find((candidate) => candidate.nodeId === nodeId && (projectId == null || candidate.projectId === projectId));
    if (!file) {
      return blockedPreview(nodeId, 0, "", "Missing file", mode, "This file isn't in the example project.", "missing");
    }
    if (!policy?.allowSensitiveReveal && (file.isSensitive || file.protectedLevel)) {
      return blockedPreview(nodeId, file.projectId, file.path, file.displayName, mode, "Showing private files is turned off. To show one, choose \"Let me show individual files\" in Settings › Protected files.", "blocked");
    }
    if (isStrongProtectedFixturePath(file.path)) {
      return blockedPreview(nodeId, file.projectId, file.path, file.displayName, mode, NEVER_SHOWN_REASON, "blocked");
    }
    const body = fixtureBody(file);
    if (body === undefined) {
      return blockedPreview(nodeId, file.projectId, file.path, file.displayName, mode, "This example file has no contents to show.", "unsupported");
    }
    const rendered = renderMarkdownSafe(body);
    return {
      nodeId,
      projectId: file.projectId,
      path: file.path,
      displayPath: file.path,
      displayName: file.displayName,
      mode,
      state: "ready",
      fileKind: file.isMarkdown || file.isContext ? "markdown" : "text",
      sizeBytes: new TextEncoder().encode(body).length,
      truncated: false,
      previewLimitBytes: 2 * 1024 * 1024,
      systemErrorCode: null,
      wasRevealed: true,
      source: mode === "source" ? body : null,
      renderedHtml: mode === "rendered" ? (file.isMarkdown || file.isContext ? rendered.html : `<pre><code>${escapeForPre(body)}</code></pre>`) : null,
      blockedReason: null,
      headings: rendered.headings,
      links: rendered.links
    };
  },

  async quickOpen(query: string, limit = 20): Promise<QuickOpenResult[]> {
    return files
      .map((file) => {
        const project = projects.find((candidate) => candidate.id === file.projectId);
        return {
          file,
          score: score(file.displayName, file.path, project?.name ?? "", project?.path ?? "", query)
        };
      })
      .filter((item) => item.score > 0)
      .sort((left, right) => right.score - left.score || left.file.displayName.localeCompare(right.file.displayName))
      .slice(0, limit)
      .map(({ file, score }) => ({ nodeId: file.nodeId, projectId: file.projectId, label: file.displayName, path: file.path, itemKind: "file", score }));
  },

  async searchDocuments(filters: { query: string; projectId?: number | null; indexedKind?: string; pathFilter?: string; nameFilter?: string; limit?: number; includeFixtureProjects?: boolean }): Promise<DocumentSearchResult> {
    const started = performance.now();
    const boundedFilters = prepareDocumentSearchFilters(filters);
    const needle = boundedFilters.query.trim().toLowerCase();
    const terms = documentSearchQueryTerms(needle);
    const limit = boundedFilters.limit;
    const pathNeedle = boundedFilters.pathFilter?.trim().toLowerCase().replaceAll("\\", "/") ?? "";
    const nameNeedle = boundedFilters.nameFilter?.trim().toLowerCase() ?? "";
    const visibleProjectIds = boundedFilters.includeFixtureProjects === false
      ? new Set(projects.filter((project) => project.source !== "fixture").map((project) => project.id))
      : null;
    if (needle.length < 2 || terms.length === 0) return { hits: [], truncated: false, durationMs: 0 };
    const matches = files
      .filter((file) => {
        const body = file.body?.toLowerCase();
        return !file.isSensitive && !file.protectedLevel && body != null && terms.every((term) => body.includes(term));
      })
      .filter((file) => !visibleProjectIds || visibleProjectIds.has(file.projectId))
      .filter((file) => !boundedFilters.projectId || file.projectId === boundedFilters.projectId)
      .filter((file) => {
        if (boundedFilters.indexedKind === "context") return file.isContext;
        if (boundedFilters.indexedKind === "markdown") return file.isMarkdown;
        return true;
      })
      .filter((file) => !pathNeedle || file.path.toLowerCase().includes(pathNeedle))
      .filter((file) => !nameNeedle || file.displayName.toLowerCase().includes(nameNeedle));
    const hits = matches.slice(0, limit);
    return {
      hits: hits.map((file) => ({
        nodeId: file.nodeId,
        projectId: file.projectId,
        title: file.displayName,
        path: file.path,
        snippet: snippet(file.body ?? "", needle)
      })),
      truncated: matches.length > limit,
      durationMs: Math.round(performance.now() - started)
    };
  },

  async resolveLocalLink(projectId: number, fromNodeId: number, target: string): Promise<number | null> {
    const from = files.find((file) => file.projectId === projectId && file.nodeId === fromNodeId);
    if (!from) return null;
    const resolved = resolveFixturePath(from.path, target);
    return files.find((file) => file.projectId === projectId && file.path === resolved)?.nodeId ?? null;
  },

  async nodeRelationships(projectId: number, nodeId: number): Promise<NodeRelationships> {
    const relationships = buildFixtureRelationships();
    return {
      nodeId,
      projectId,
      outgoing: relationships.filter((relationship) => relationship.sourceNodeId === nodeId && relationship.source.projectId === projectId).map((relationship) => relationship.target),
      incoming: relationships.filter((relationship) => relationship.targetNodeId === nodeId && relationship.target.projectId === projectId).map((relationship) => relationship.source),
      issues: buildFixtureRelationshipIssues().filter((issue) => issue.nodeId === nodeId && issue.projectId === projectId)
    };
  },

  // The web/dev shell has no DPAPI; keep the discovery snapshot in memory only so no
  // inventory data is ever written to plaintext browser storage.
  async cacheDiscoverySnapshot(snapshot: string): Promise<void> {
    fixtureDiscoverySnapshot = snapshot.length > 0 ? snapshot : null;
  },

  async readDiscoverySnapshot(): Promise<string | null> {
    return fixtureDiscoverySnapshot;
  },

  // Browser rehearsal has no encrypted catalog. Keep saved filters in memory
  // only; a reload deliberately clears them instead of using plaintext storage.
  async saveLostProjectPresets(presetsJson: string): Promise<void> {
    fixtureLostProjectPresets = presetsJson;
  },

  async readLostProjectPresets(): Promise<string> {
    return fixtureLostProjectPresets;
  },

  async projectGraphMap(projectId: number, limit = 300): Promise<GraphMap> {
    const project = projects.find((item) => item.id === projectId);
    if (!project) {
      return { projectId, nodes: [], edges: [], issues: [], totalNodes: 0, totalEdges: 0, totalIssues: 0, partial: false };
    }
    // Keep expanded fixture pages observable long enough to exercise pause/resume
    // in browser QA. The desktop backend does not use this synthetic delay.
    if (limit > 300) {
      await new Promise((resolve) => setTimeout(resolve, 500));
    }
    const base = `${project.path}`;
    if (visualAcceptanceState !== "saturated") return exampleGraphMap(project, limit);
    const coreNodes = [
      {
        nodeId: project.id, projectId: project.id, path: project.path, displayName: project.name,
        itemKind: "project", graphKind: "project", confidence: "High", details: [],
        physicalBytes: null, protectedOrSensitive: false, sharedProjectIds: [project.id]
      },
      {
        nodeId: 90001, projectId: project.id, path: `${base}/workflows/portrait.workflow.json`, displayName: "portrait.workflow.json",
        itemKind: "file", graphKind: "workflow", confidence: "High", details: ["Workflow JSON", "1 model reference"],
        physicalBytes: 4096, protectedOrSensitive: false, sharedProjectIds: [project.id]
      },
      {
        nodeId: 90002, projectId: project.id, path: `${base}/models/checkpoints/sdxl_base.safetensors`, displayName: "sdxl_base.safetensors",
        itemKind: "file", graphKind: "model:checkpoint", confidence: "High",
        details: ["Safetensors header", "Architecture: stable-diffusion-xl-base-v1", "2 tensors"],
        physicalBytes: 6_938_000_000, protectedOrSensitive: false, sharedProjectIds: [project.id]
      },
      {
        nodeId: 90003, projectId: project.id, path: `${base}/models/loras/unused_style.safetensors`, displayName: "unused_style.safetensors",
        itemKind: "file", graphKind: "model:lora", confidence: "High",
        details: ["Safetensors header", "Title: Unused Style LoRA", "1 tensor"],
        physicalBytes: 151_000_000, protectedOrSensitive: false, sharedProjectIds: [project.id]
      },
      {
        nodeId: 90004, projectId: project.id, path: `${base}/models/vae/shared_vae.safetensors`, displayName: "shared_vae.safetensors",
        itemKind: "file", graphKind: "model:vae", confidence: "High", details: ["Safetensors header", "2 tensors"],
        physicalBytes: 335_000_000, protectedOrSensitive: false, sharedProjectIds: [project.id, project.id + 1000]
      },
      {
        nodeId: 90005, projectId: project.id, path: `${base}/.cache/huggingface`, displayName: "huggingface",
        itemKind: "directory", graphKind: "cache", confidence: "High", details: ["Hugging Face cache", "shared by default"],
        physicalBytes: 12_000_000_000, protectedOrSensitive: false, sharedProjectIds: [project.id]
      }
    ];
    // Browser-only stress fixture: reproduce a dependency-heavy project without
    // touching the user's real inventory. The first request stays bounded at 300;
    // the Hangar Map can then exercise complete-map loading, pause/resume and the
    // separation between direct review signals and vendored cache observations.
    const cacheNodes = Array.from({ length: 1360 }, (_, index) => {
      const nodeId = 91_000 + index;
      const workflow = index % 12 === 0;
      const path = workflow
        ? `${base}/.local/cargo/registry/src/package-${index}/workflows/example-${index}.json`
        : `${base}/.local/cargo/registry/cache/models/dependency-${index}.safetensors`;
      return {
        nodeId,
        projectId: project.id,
        path,
        displayName: path.split("/").pop() ?? path,
        itemKind: "file",
        graphKind: workflow ? "workflow" : "model:checkpoint",
        confidence: "Low",
        details: ["Dependency-cache fixture"],
        physicalBytes: workflow ? 2048 : 1_048_576,
        protectedOrSensitive: false,
        sharedProjectIds: [project.id]
      };
    });
    const nodes = [...coreNodes, ...cacheNodes];
    const edges = [
      { sourceNodeId: 90001, sourceProjectId: project.id, targetNodeId: 90002, kind: "workflow_references_model", confidence: "High", evidence: "ckpt_name: sdxl_base.safetensors" }
    ];
    const issues = Array.from({ length: 348 }, (_, index) => {
      const source = cacheNodes[(index * 12) % cacheNodes.length];
      return {
        nodeId: source.nodeId,
        projectId: project.id,
        sourcePath: source.path,
        kind: "missing_model_reference",
        confidence: "Low",
        target: `dependency-model-${index}.safetensors`,
        evidence: "Dependency-cache stress fixture; not a direct project review signal."
      };
    });
    return {
      projectId,
      nodes: nodes.slice(0, limit),
      edges,
      issues,
      totalNodes: nodes.length,
      totalEdges: edges.length,
      totalIssues: issues.length,
      partial: false
    };
  },

  async graphOrphans(limit = 50): Promise<OrphanCandidates> {
    return fixtureApi.orphanAssetCandidates({ limit });
  },

  async orphanAssetCandidates(filters: { minSizeBytes?: number; projectId?: number | null; assetKind?: string; minConfidence?: string; includePartial?: boolean; limit?: number; includeFixtureProjects?: boolean }): Promise<OrphanCandidates> {
    const referenced = new Set(buildFixtureRelationships().map((relationship) => relationship.targetNodeId));
    const limit = filters.limit ?? 50;
    const candidates = files
      .filter((file) => !file.isContext && !file.isSensitive && !file.protectedLevel && !referenced.has(file.nodeId))
      .filter((file) => filters.includeFixtureProjects !== false || projects.some((project) => project.id === file.projectId && project.source !== "fixture"))
      .filter((file) => !filters.projectId || file.projectId === filters.projectId)
      .map(fileToOrphanCandidate)
      .filter((candidate): candidate is OrphanCandidate => candidate !== null)
      .filter((candidate) => (candidate.physicalBytes ?? 0) >= (filters.minSizeBytes ?? 0))
      .filter((candidate) => confidenceRank(candidate.confidence) >= confidenceRank(filters.minConfidence ?? "Low"))
      .filter((candidate) => assetKindMatches(filters.assetKind ?? "all", assetKindForPath(candidate.path)));
    return {
      candidates: candidates.slice(0, limit),
      total: candidates.length
    };
  },

  async lostProjectCandidates(filters: { minSizeBytes?: number; projectId?: number | null; stalePreset?: string; signals?: string[]; keyword?: string; includePartial?: boolean; limit?: number; includeFixtureProjects?: boolean }): Promise<LostProjectCandidates> {
    const limit = filters.limit ?? 50;
    const requestedSignals = filters.signals ?? [];
    const keyword = filters.keyword?.trim().toLowerCase() ?? "";
    const candidates = projects
      .filter((project) => filters.includeFixtureProjects !== false || project.source !== "fixture")
      .filter((project) => !filters.projectId || project.id === filters.projectId)
      .map((project): LostProjectCandidate => {
        const projectFiles = files.filter((file) => file.projectId === project.id);
        const apparentBytes = projectFiles.reduce((total, file) => total + (file.body?.length ?? 0), 0);
        const signals = lostFixtureSignals(project, projectFiles);
        if (keyword && `${project.name} ${project.path}`.toLowerCase().includes(keyword)) {
          signals.push("keyword_match");
        }
        // Mirrors hangar-db lost_project_confidence: only reasons that suggest the
        // project was left alone count ("keyword_match" and "partial_inventory" don't).
        const leftAlone = signals.filter((signal) => !LOST_FIXTURE_SIGNALS_NOT_LEFT_ALONE.has(signal)).length;
        const confidence = leftAlone >= 3 ? "High" : leftAlone >= 2 ? "Medium" : "Low";
        return {
          projectId: project.id,
          nodeId: project.id,
          navId: null,
          candidateKind: "project",
          displayName: project.name,
          path: project.path,
          confidence,
          reason: lostFixtureReason(signals, confidence),
          signals,
          apparentBytes,
          physicalBytes: apparentBytes,
          footprintPartial: false
        };
      })
      .filter((candidate) => (candidate.physicalBytes ?? 0) >= (filters.minSizeBytes ?? 0))
      .filter((candidate) => !keyword || candidate.signals.includes("keyword_match"))
      .filter((candidate) => requestedSignals.length === 0 || requestedSignals.every((signal) => candidate.signals.includes(signal)))
      .filter((candidate) => {
        if (filters.stalePreset === "quiet" || filters.stalePreset === "forgotten") return candidate.signals.includes("no_recent_opens");
        if (filters.stalePreset === "unfinished") return candidate.signals.includes("no_context") || candidate.signals.includes("name_markers");
        if (filters.stalePreset === "untracked") return candidate.signals.includes("git_absent");
        if (filters.stalePreset === "suspicious") return candidate.signals.length >= 2;
        if (filters.stalePreset === "custom") return requestedSignals.length > 0 || Boolean(keyword);
        return candidate.signals.length > 0;
      });
    return {
      candidates: candidates.slice(0, limit),
      total: candidates.length
    };
  },

  async projectDiscoveryReport(limit = 100, sessionLimit = limit): Promise<ProjectDiscoveryReport> {
    const candidates = projects.map((project, index) => ({
      path: project.path,
      displayName: project.name,
      projectKind: index === 0 ? "ai_assisted_project" : "documentation_project",
      confidence: index === 0 ? "High" : "Medium",
      score: index === 0 ? 92 : 54,
      sourceKinds: index === 0 ? ["known_folder", "codex_sessions", "opencode_state", "omp_sessions"] : ["known_folder"],
      signals: [
        {
          kind: "readme",
          label: "README project context",
          detail: "README.md",
          confidence: "High"
        },
        {
          kind: "already_registered",
          label: "Already registered in Code Hangar",
          detail: null,
          confidence: "High"
        }
      ],
      alreadyRegistered: true,
      existingProjectId: project.id,
      overlapKind: "already_registered",
      nestedUnderRegistered: null,
      containsRegisteredRoots: [],
      estimatedFiles: files.filter((file) => file.projectId === project.id).length,
      estimatedBytes: files
        .filter((file) => file.projectId === project.id)
        .reduce((total, file) => total + (file.body?.length ?? 0), 0),
      estimatePartial: visualAcceptanceState === "partial" && project.id === projects[0]?.id
    }));
    const sessions: ProjectDiscoveryReport["sessions"] = visualAcceptanceState === "saturated"
      ? Array.from({ length: 240 }, (_, index) => {
        const project = projects[index % projects.length];
        const ordinal = String(index + 1).padStart(3, "0");
        return {
          path: `fixture://codex/sessions/saturated-${ordinal}.jsonl`,
          displayName: `Long acceptance session ${ordinal} with a descriptive title`,
          sourceKind: index % 3 === 0 ? "claude_code_sessions" : index % 3 === 1 ? "cursor_sessions" : "codex_sessions",
          sourceLabel: "Many example AI conversations",
          sessionKind: index % 3 === 0 ? "Claude" : index % 3 === 1 ? "Cursor" : "ChatGPT",
          confidence: "High",
          linkedProjectPaths: [project.path],
          linkedRegisteredProjectIds: [project.id],
          association: "registered_project"
        };
      })
      : projects.length > 0
        ? EXAMPLE_CONVERSATIONS.map((conversation) => {
          // Each example conversation belongs to the project whose badges name its app.
          const project = projects.find((candidate) => candidate.id === conversation.projectId) ?? projects[0];
          return {
            path: conversation.path,
            displayName: conversation.title,
            sourceKind: conversation.sourceKind,
            sourceLabel: conversation.sourceLabel,
            sessionKind: conversation.sessionKind,
            confidence: "High",
            linkedProjectPaths: [project.path],
            linkedRegisteredProjectIds: [project.id],
            association: "registered_project" as const
          };
        })
        : [];
    return {
      candidates: limit === 0 ? candidates : candidates.slice(0, limit),
      sessions: sessionLimit === 0 ? sessions : sessions.slice(0, sessionLimit),
      searchedLocations: [
        {
          sourceKind: "known_folder",
          sourceLabel: "Example project folders",
          path: "fixture://projects",
          exists: true,
          detail: "Example data for the browser preview. The Code Hangar app reads your real folders and AI conversations."
        },
        {
          sourceKind: "codex_sessions",
          sourceLabel: "Example ChatGPT conversations",
          path: "fixture://codex/sessions",
          exists: true,
          detail: "Example conversation details, made up for the browser preview."
        }
      ],
      durationMs: 12,
      totalCandidates: candidates.length,
      totalSessions: sessions.length
    };
  },

  async projectDiscoveryDeepScan(rootPath: string, limit = 250, sessionLimit = limit): Promise<ProjectDiscoveryReport> {
    const report = await this.projectDiscoveryReport(limit, sessionLimit);
    return {
      ...report,
      searchedLocations: [
        {
          sourceKind: "deep_scan_root",
          sourceLabel: "Example folder you picked",
          path: rootPath,
          exists: true,
          detail: "Example search of the folder you picked, made up for the browser preview."
        },
        ...report.searchedLocations
      ],
      durationMs: report.durationMs + 8
    };
  },

  async detectInstalledApps(): Promise<InstalledApp[]> {
    // A representative mix so the dev UI exercises the "only show installed" path.
    return [
      { id: "opencode", label: "OpenCode", present: true },
      { id: "omp", label: "Oh My Pi", present: true },
      { id: "claude", label: "Claude Code", present: true },
      { id: "codex", label: "ChatGPT", present: true },
      { id: "cursor", label: "Cursor", present: true },
      { id: "antigravity", label: "Antigravity", present: false },
      { id: "hermes", label: "Hermes / NemoClaw", present: false }
    ];
  },

  async wslScanEnabled(): Promise<boolean> {
    return false;
  },

  async setWslScanEnabled(_enabled: boolean): Promise<void> {
    // No persisted setting in the fixture backend.
  },

  async duplicateCandidates(filters: { minSizeBytes?: number; projectId?: number | null; fileKind?: string; currentFileNodeId?: number | null; limit?: number; includeFixtureProjects?: boolean } = {}): Promise<DuplicateCandidates> {
    const groups = buildFixtureDuplicateCandidates(filters);
    const limit = filters.limit ?? 25;
    const visibleGroups = limit === 0 ? groups : groups.slice(0, limit);
    return {
      groups: visibleGroups,
      total: groups.length
    };
  },

  async confirmDuplicateGroup(nodeId: number): Promise<DuplicateConfirmation> {
    const groups = buildFixtureDuplicateCandidates({ minSizeBytes: 0 });
    const group = groups.find((candidate) => candidate.members.some((member) => member.nodeId === nodeId));
    if (!group) {
      return {
        targetNodeId: nodeId,
        confirmedGroups: [],
        checkedFiles: 0,
        bytesHashed: 0,
        reclaimableBytes: 0,
        partial: false
      };
    }
    const physicalValues = group.members.map((member) => member.physicalBytes ?? 0);
    const total = physicalValues.reduce((acc, value) => acc + value, 0);
    const kept = physicalValues.length > 0 ? Math.max(...physicalValues) : 0;
    const reclaimable = Math.max(0, total - kept);
    return {
      targetNodeId: nodeId,
      confirmedGroups: [
        {
          fullHash: `fixture-full-${group.hashPartial}`,
          sizeBytes: group.sizeBytes,
          memberCount: group.members.length,
          reclaimableBytes: reclaimable,
          confidence: "High",
          members: group.members
        }
      ],
      checkedFiles: group.members.length,
      bytesHashed: group.sizeBytes * group.members.length,
      reclaimableBytes: reclaimable,
      partial: false
    };
  },

  async nodeOrphanStatus(projectId: number, nodeId: number): Promise<OrphanStatus> {
    const file = files.find((candidate) => candidate.projectId === projectId && candidate.nodeId === nodeId);
    if (!file) {
      return {
        nodeId,
        projectId,
        evaluated: false,
        isCandidate: false,
        candidateKind: null,
        confidence: null,
        reason: "This file isn't in Code Hangar's list.",
        incomingReferences: 0,
        protectedOrSensitive: false,
        physicalBytes: null,
        footprintPartial: false
      };
    }
    const incomingReferences = buildFixtureRelationships().filter((relationship) => relationship.targetNodeId === nodeId).length;
    const detectedKind = assetKindForPath(file.path);
    const orphanKind = ["image", "video", "media", "model", "data"].includes(detectedKind) ? detectedKind : null;
    const isCandidate = Boolean(orphanKind) && !file.isContext && !file.isSensitive && !file.protectedLevel && incomingReferences === 0;
    return {
      nodeId,
      projectId,
      evaluated: true,
      isCandidate,
      candidateKind: isCandidate ? orphanKind : null,
      confidence: isCandidate ? (file.path.includes("unused") ? "High" : "Medium") : null,
      // Same words as hangar-db load_node_orphan_status. "priority context" is
      // the marker ui.tsx reads to recognise a project doc; it isn't shown.
      reason: isCandidate
        ? `${({ image: "Image", video: "Video", media: "Audio file", model: "Model file", data: "Data or archive file" } as Record<string, string>)[orphanKind ?? ""] ?? "File"} with no known links`
        : file.isContext
          ? "Project docs (priority context files) are never listed under Files with no known links."
          : incomingReferences > 0
            ? "Other files in your projects link to this file."
            : file.isSensitive || file.protectedLevel
              ? "Private and protected files are never listed under Files with no known links."
              : "Only media, model and data files are checked for links, so this kind of file isn't listed.",
      incomingReferences,
      protectedOrSensitive: file.isSensitive || Boolean(file.protectedLevel),
      physicalBytes: file.body?.length ?? null,
      footprintPartial: false
    };
  },

  async projectRecoverableSummary(projectId: number): Promise<RecoverableSummary> {
    return fixtureRecoverableSummary(projectId);
  },

  async nodeRecoverableSummary(nodeId: number): Promise<RecoverableSummary> {
    const file = files.find((candidate) => candidate.nodeId === nodeId);
    return fixtureRecoverableSummary(file?.projectId ?? nodeId, nodeId);
  },

  async operationPlanBuild(targetNodeId: number, actionLabel: string): Promise<OperationPlan> {
    return fixtureOperationPlan(targetNodeId, actionLabel);
  },

  async riskReportBuild(plan: OperationPlan): Promise<RiskReport> {
    return fixtureRiskReport(plan);
  },

  async riskReportBuildForTarget(targetNodeId: number, actionLabel: string): Promise<RiskReport> {
    return fixtureRiskReport(fixtureOperationPlan(targetNodeId, actionLabel));
  },

  async riskReportExport(report: RiskReport, path: string): Promise<ExportResult> {
    return { path, bytesWritten: JSON.stringify(report, null, 2).length };
  },

  async recentItemsList(limit = 20): Promise<RecentItem[]> {
    return recentItems.slice(0, limit);
  },

  async pinnedItemsList(): Promise<PinnedItem[]> {
    return pinnedItems;
  },

  async pinItem(nodeId: number, itemKind: string, projectId?: number | null): Promise<void> {
    const file = files.find((candidate) => candidate.nodeId === nodeId && (projectId == null || candidate.projectId === projectId));
    if (itemKind !== "project" && projectId != null && !file) {
      throw new Error("The requested item does not belong to that project.");
    }
    const ownerProjectId = itemKind === "project" ? nodeId : projectId ?? file?.projectId ?? null;
    if (!pinnedItems.some((item) => item.nodeId === nodeId && item.projectId === ownerProjectId && item.itemKind === itemKind)) {
      pinnedItems = [{ nodeId, projectId: ownerProjectId, itemKind, path: file?.path ?? "", pinnedAt: new Date().toISOString() }, ...pinnedItems];
    }
  },

  async unpinItem(nodeId: number, itemKind: string, projectId?: number | null): Promise<void> {
    if (itemKind !== "project" && projectId != null && !files.some((candidate) => candidate.nodeId === nodeId && candidate.projectId === projectId)) {
      throw new Error("The requested item does not belong to that project.");
    }
    pinnedItems = pinnedItems.filter((item) => !(
      item.nodeId === nodeId
      && item.itemKind === itemKind
      && (projectId == null || item.projectId === projectId)
    ));
  },

  async commentsForNode(nodeId: number): Promise<Comment[]> {
    return comments.filter((comment) => comment.nodeId === nodeId);
  },

  async commentsCountForNode(nodeId: number): Promise<number> {
    return comments.filter((comment) => comment.nodeId === nodeId).length;
  },

  async commentAdd(nodeId: number, body: string, author?: string, source?: string): Promise<Comment> {
    const trimmed = body.trim();
    if (!trimmed) throw new Error("Write something in the comment first.");
    const now = new Date().toISOString();
    const file = files.find((candidate) => candidate.nodeId === nodeId);
    const comment: Comment = {
      id: nextCommentId++,
      nodeId,
      projectId: file?.projectId ?? null,
      body: trimmed,
      author: author?.trim() || "user",
      source: source?.trim() || "user",
      createdAt: now,
      updatedAt: now,
    };
    comments = [...comments, comment];
    return comment;
  },

  async commentEdit(commentId: number, body: string): Promise<Comment> {
    const trimmed = body.trim();
    if (!trimmed) throw new Error("Write something in the comment first.");
    const existing = comments.find((comment) => comment.id === commentId);
    if (!existing) throw new Error("That comment no longer exists.");
    existing.body = trimmed;
    existing.updatedAt = new Date().toISOString();
    return existing;
  },

  async commentDelete(commentId: number): Promise<void> {
    comments = comments.filter((comment) => comment.id !== commentId);
  },

  async rootsList(): Promise<ScanRoot[]> {
    return scanRoots;
  },

  async rootsAdd(path: string): Promise<ScanRoot> {
    const existing = scanRoots.find((root) => root.path === path);
    if (existing) return existing;
    const root = { id: scanRoots.length + 1, path, enabled: true, lastScannedAt: null };
    scanRoots = [...scanRoots, root];
    if (!projects.some((project) => project.path === path)) {
      const parts = path.replace(/\\/g, "/").split("/").filter(Boolean);
      projects = [
        ...projects,
        {
          id: 1000 + root.id,
          name: parts.at(-1) ?? path,
          path,
          source: "scan",
          contextCount: 0,
          pinned: false,
          protectedLevel: null,
          scanState: "outdated",
          scanRootId: root.id
        }
      ];
    }
    const project = projects.find((candidate) => candidate.path === path);
    if (project) reattachFixtureNotes(project);
    return root;
  },

  async rootsSetEnabled(rootId: number, enabled: boolean): Promise<ScanRoot> {
    scanRoots = scanRoots.map((root) => root.id === rootId ? { ...root, enabled } : root);
    return scanRoots.find((root) => root.id === rootId) ?? { id: rootId, path: "", enabled, lastScannedAt: null };
  },

  async rootsUnregister(rootId: number, keepNotes = true): Promise<void> {
    const removed = scanRoots.find((root) => root.id === rootId);
    scanRoots = scanRoots.filter((root) => root.id !== rootId);
    if (removed) {
      const leavingProjects = projects.filter((project) => project.scanRootId === rootId || project.path === removed.path);
      const leaving = leavingProjects.map((project) => project.id);
      if (keepNotes) keepFixtureNotes(leavingProjects);
      else {
        comments = comments.filter((comment) => !fixtureCommentBelongsTo(comment, leaving));
        keptNotes = keptNotes.filter((note) => !leavingProjects.some((project) => project.path === note.folderKey));
      }
      projects = projects.filter((project) => !leaving.includes(project.id));
    }
  },

  async projectsUnregister(projectId: number, keepNotes = true): Promise<void> {
    const leavingProjects = projects.filter((project) => project.id === projectId);
    if (keepNotes) keepFixtureNotes(leavingProjects);
    else {
      comments = comments.filter((comment) => !fixtureCommentBelongsTo(comment, [projectId]));
      keptNotes = keptNotes.filter((note) => !leavingProjects.some((project) => project.path === note.folderKey));
    }
    projects = projects.filter((project) => project.id !== projectId);
  },

  async projectRemovalSummary(projectId: number): Promise<ProjectRemovalSummary> {
    const project = projects.find((candidate) => candidate.id === projectId);
    return {
      notesAndComments: comments.filter((comment) => fixtureCommentBelongsTo(comment, [projectId])).length
        + (project ? keptNotes.filter((note) => note.folderKey === project.path).length : 0),
      reviewHistory: false,
      exampleProject: !project || project.source === "fixture"
    };
  },

  async resetAllProjects(_options: { keepRecovery: boolean } = { keepRecovery: true }): Promise<number> {
    // Like the real restart, both choices forget real projects, folders, notes
    // and recent items. The browser shell keeps no Recovery records to carry.
    const removed = projects.filter((project) => project.source !== "fixture").length;
    projects = projects.filter((project) => project.source === "fixture");
    scanRoots = [];
    comments = [];
    keptNotes = [];
    recentItems = [];
    return removed;
  },

  async keptNotesWaiting(): Promise<KeptNote[]> {
    return keptNotes
      .map(({ body: _body, author: _author, source: _source, ...note }): KeptNote => ({
        ...note,
        reason: scanRoots.some((root) => root.path === note.folderKey) ? "itemNotInList" : "folderNotAdded"
      }))
      .reverse();
  },

  async keptNoteDelete(kind: KeptNote["kind"], id: number): Promise<number> {
    const before = keptNotes.length;
    keptNotes = keptNotes.filter((note) => !(note.kind === kind && note.id === id));
    return before - keptNotes.length;
  },

  async keptNotesDeleteFolder(folderKey: string): Promise<number> {
    const before = keptNotes.length;
    keptNotes = keptNotes.filter((note) => note.folderKey !== folderKey);
    return before - keptNotes.length;
  },

  async compactDatabase(): Promise<void> {
    // No real file to shrink in the browser fixture shell: the request is accepted.
  },

  async restartApp(): Promise<void> {
    // In the browser fixture shell there is no process to relaunch; reload to
    // simulate a fresh start.
    if (typeof window !== "undefined") {
      window.location.reload();
    }
  },

  async scanStart(_rootIds?: number[]): Promise<string> {
    return "browser-fixture-scan";
  },

  async scanResumeSubtree(_navId: number): Promise<string> {
    return "browser-fixture-subtree-scan";
  },

  async scanCancel(_jobId: string): Promise<void> {
    return;
  },

  async scanStatus(jobId: string) {
    const now = Date.now();
    return { jobId, state: "completed", scanPhase: "completed", scannedFiles: 0, indexedDocuments: 0, startedAtMs: now, phaseStartedAtMs: now, lastProgressAtMs: now, updatedAtMs: now, estimatedTotalFiles: null, estimatedTotalBytes: null, workerCount: null, partial: false, rootIds: [], rootPaths: [], currentPath: null, error: null, message: "The browser preview shows example data only. The Code Hangar app scans your real folders." };
  },

  async zonesList(): Promise<ProtectedZone[]> {
    return [
      { id: 1, patternType: "glob", pattern: "**/.git/**", level: "no_preview", source: "builtin" },
      { id: 2, patternType: "glob", pattern: "**/.env", level: "no_preview", source: "builtin" },
      { id: 3, patternType: "glob", pattern: "**/*credential*", level: "no_preview", source: "builtin" }
    ];
  },

  async securityStatus(): Promise<SecurityStatus> {
    return {
      outboundNetwork: connectorAcceptanceFixture
        ? "Only when you send something from the desktop app. This preview never uses the internet."
        : "None. This preview never uses the internet.",
      mutationExecutor: "Not available in this preview. The desktop app asks for a cleanup check and your confirmation before any backup or move.",
      agentIpc: connectorAcceptanceFixture
        ? "Apps connect only to the desktop app, not to this preview."
        : "Not available in this preview.",
      activeFeatures: connectorAcceptanceFixture ? ["core", "agent_automation"] : ["core"],
      notes: ["Previews never run scripts or load images from the internet.", "What's inside private and protected files stays hidden and out of search, unless you choose to show one."]
    };
  },

  async mutationModeStatus(): Promise<boolean> {
    return false;
  },

  async mutationFinalRemoveEnabled(): Promise<boolean> {
    return false;
  },

  async recoveryPending(): Promise<RecoveryPending> {
    return {
      enabled: false,
      pending: false,
      operations: [],
      message: "The browser preview shows example data only, so there's no unfinished action to check."
    };
  },

  async recoveryResolve(decision: RecoveryResolveDecision): Promise<RecoveryResolveResult> {
    return {
      action: decision,
      recoveredOperations: 0,
      rolledBackItems: 0,
      message: "The browser preview shows example data only, so there's no unfinished action to check."
    };
  },

  async mutationTokenIssue(action: "enter_mutation_mode" | "final_remove"): Promise<MutationTokenResult> {
    return { action, token: `fixture-${action}` };
  },

  async mutationBackupStart(
    plan: OperationPlan,
    destinationRoot: string,
    _level: "minimal" | "standard" | "full",
    _allowSameVolume: boolean,
    includeProtected: boolean,
    _token: string,
    purpose?: MutationBackupPurpose
  ): Promise<MutationBackupSummary> {
    if (purpose === "delete") {
      // Back up, then delete copies only the files the delete can take.
      if (includeProtected) {
        throw new Error("A backup before a delete never copies private files, because they stay in the project. Nothing was copied.");
      }
      const copied = fixtureDeleteFiles(plan).filter((file) => file.kept === null);
      const backupId = fixtureNextDeleteBackupId;
      fixtureNextDeleteBackupId += 1;
      fixtureDeleteBackups.set(backupId, { folder: destinationRoot, targetFingerprint: plan.targetFingerprint });
      return {
        backupId,
        manifestPath: `${destinationRoot}/codehangar-backup-manifest.json`,
        totalBytes: copied.reduce((total, file) => total + file.bytes, 0),
        verified: true,
        itemCount: copied.length
      };
    }
    return {
      backupId: 1,
      manifestPath: `${destinationRoot}/codehangar-backup-manifest.json`,
      totalBytes: plan.recoverableBytes.total,
      verified: true,
      itemCount: plan.items.length
    };
  },

  async mutationMoveStart(plan: OperationPlan, holdingRoot: string, _verifiedBackupId: number, _includeProtected: boolean, _token: string): Promise<MutationMoveSummary> {
    return {
      operationId: 1,
      entries: plan.items.map((item, index) => ({
        originalPath: item.path,
        storedPath: `${holdingRoot}/${item.displayName || `item-${index}`}`,
        outcome: "Moved",
        bytes: item.sizeApparent,
        spaceRecovered: 0,
        detail: null
      })),
      spaceRecovered: 0,
      moved: plan.items.length,
      skipped: 0,
      failed: 0,
      removedDirs: 0,
      removedLinks: 0
    };
  },

  async mutationPreviewProtected(_plan: OperationPlan): Promise<MutationProtectedPreview> {
    return { protected: [], reparse: [] };
  },

  async mutationRestoreStart(entryId: number, _token: string): Promise<MutationRestoreSummary> {
    return {
      entryId,
      outcome: "restored",
      originalPath: "fixture://restored",
      restoredPath: "fixture://restored",
      conflictPath: null,
      reregisteredPath: "fixture://restored"
    };
  },

  async mutationRestoreToFolderStart(entryId: number, destinationRoot: string, _token: string): Promise<MutationRestoreSummary> {
    return {
      entryId,
      outcome: "restored_elsewhere",
      originalPath: "fixture://original",
      restoredPath: `${destinationRoot}/fixture-restored`,
      conflictPath: null
    };
  },

  // The fixture has no recovery folder (mutationActivityLog lists no files), so
  // no group has files to list.
  async mutationRestorableEntries(_scope: RestorableEntriesScope): Promise<MutationRestorableEntries> {
    return { entries: [], total: 0, truncated: false };
  },

  async mutationFinalRemoveStart(entryId: number, _token: string): Promise<MutationFinalRemoveSummary> {
    return { entryId, freedBytes: 0 };
  },

  async mutationFinalRemovePreview(scope: FinalRemoveScope): Promise<FinalRemoveBatchPreview> {
    return fixtureFinalRemovePreview(scope);
  },

  async mutationFinalRemoveConfirm(
    previewId: string,
    previewDigest: string,
    selectedTopologyGroupIds: string[]
  ): Promise<FinalRemoveConfirmationToken> {
    const preview = fixtureFinalRemovePreviews.get(previewId);
    if (!preview
      || !/^fixture-preview:[0-9a-f]{64}$/u.test(previewId)
      || !/^v2:[0-9a-f]{64}$/u.test(previewDigest)
      || preview.previewDigest !== previewDigest) {
      throw new Error("The fixture final-cleanup preview is no longer valid.");
    }
    const uniqueTopologyGroupIds = Array.from(new Set(selectedTopologyGroupIds));
    const eligibleIds = new Set(preview.eligibleTopologyGroupIds);
    const selectedIds = new Set(uniqueTopologyGroupIds);
    const heldMembersByTopology = new Map<string, FinalRemoveObjectDecision[]>();
    for (const object of preview.objects) {
      if (object.lifecycle !== "held") continue;
      const members = heldMembersByTopology.get(object.topologyGroupId) ?? [];
      members.push(object);
      heldMembersByTopology.set(object.topologyGroupId, members);
    }
    const selectionIsAtomic = uniqueTopologyGroupIds.every((id) => {
      const members = heldMembersByTopology.get(id) ?? [];
      return eligibleIds.has(id)
        && members.length > 0
        && members.every((object) => object.eligibility === "ready" || object.eligibility === "needsArchiveV2");
    });
    const selectedObjects = preview.objects.filter((object) => (
      object.lifecycle === "held"
      && (object.eligibility === "ready" || object.eligibility === "needsArchiveV2")
      && selectedIds.has(object.topologyGroupId)
    ));
    if (uniqueTopologyGroupIds.length === 0
      || uniqueTopologyGroupIds.length !== selectedTopologyGroupIds.length
      || !selectionIsAtomic
      || selectedObjects.length > preview.maxDeleteObjects) {
      throw new Error("The fixture selection includes no eligible topology groups.");
    }
    const token = fixtureCanonicalHex(`token:${previewId}:${previewDigest}:${selectedTopologyGroupIds.join("+")}`);
    fixtureFinalRemoveConfirmations.set(token, {
      previewId,
      previewDigest,
      selectedTopologyGroupIds: [...selectedTopologyGroupIds],
      selectedEntryIds: selectedObjects.map((object) => object.entryId)
    });
    return { token, previewId, previewDigest, expiresAt: "2099-12-31T23:59:59Z" };
  },

  async mutationFinalRemoveBatchStart(request: FinalRemoveBatchStart): Promise<FinalRemoveBatchStartSummary> {
    const confirmation = fixtureFinalRemoveConfirmations.get(request.confirmationToken);
    if (!confirmation
      || confirmation.previewId !== request.previewId
      || confirmation.previewDigest !== request.previewDigest
      || confirmation.selectedTopologyGroupIds.join("\0") !== request.selectedTopologyGroupIds.join("\0")) {
      throw new Error("The fixture final-cleanup confirmation is missing, expired or bound to another preview.");
    }
    fixtureFinalRemoveConfirmations.delete(request.confirmationToken);
    const selectedEntryIds = new Set(confirmation.selectedEntryIds);
    const selectedObjects = fixtureFinalRemoveObjects.filter((object) => selectedEntryIds.has(object.entryId));
    const items = selectedObjects.map((object) => object.topologyGroupId === "fixture-topology-build"
      ? {
          entryId: object.entryId,
          state: "deleteFailed" as const,
          reasonCode: "interrupted" as const,
          error: "Synthetic fixture failure after the archive remained verified."
        }
      : { entryId: object.entryId, state: "deleted" as const });
    const deletedEntryIds = new Set(items.filter((item) => item.state === "deleted").map((item) => item.entryId));
    const failedEntryIds = new Set(items.filter((item) => item.state === "deleteFailed").map((item) => item.entryId));
    const selectedProjectIds = Array.from(new Set(selectedObjects.map((object) => object.groupId)));
    const projects = selectedProjectIds.map((groupId) => ({
      groupId,
      deleted: selectedObjects.filter((object) => object.groupId === groupId && deletedEntryIds.has(object.entryId)).length,
      kept: 0,
      failed: selectedObjects.filter((object) => object.groupId === groupId && failedEntryIds.has(object.entryId)).length
    }));
    const volumeIds = Array.from(new Set(selectedObjects.map((object) => object.heldVolumeId)));
    const volumes = volumeIds.map((volumeId) => {
      const volumeObjects = selectedObjects.filter((object) => object.heldVolumeId === volumeId);
      const released = volumeObjects
        .filter((object) => deletedEntryIds.has(object.entryId))
        .reduce((total, object) => total + (object.allocatedBytes ?? object.logicalBytes), 0);
      return {
        volumeId,
        label: volumeObjects[0]?.heldVolumeLabel ?? volumeId,
        alreadyFreedFromSourceBytes: volumeId === "fixture-volume-c" ? 4_096 : 0,
        heldAllocatedBytes: volumeObjects.reduce((total, object) => total + (object.allocatedBytes ?? object.logicalBytes), 0),
        projectedReleaseBytes: released,
        archiveRetainedAllocatedBytes: volumeId === "fixture-volume-c" ? 6_144 : 8_192,
        freeBytesBefore: 1_000_000,
        freeBytesAfter: 1_000_000 + released,
        observedDeltaBytes: released,
        quality: "observedNoisy" as const
      };
    });
    const batchId = `fixture-batch-${fixtureFinalRemoveJobs.size + 1}`;
    const jobId = `fixture-final-remove-job-${fixtureFinalRemoveJobs.size + 1}`;
    const failedObjects = failedEntryIds.size;
    fixtureFinalRemoveJobs.set(jobId, {
      progress: { batchId, phase: "finished", total: selectedObjects.length, completed: selectedObjects.length, currentPath: null },
      result: {
        batchId,
        status: failedObjects > 0 ? "partial" : "completed",
        requestedObjects: selectedObjects.length,
        deletedObjects: deletedEntryIds.size,
        keptObjects: 0,
        failedObjects,
        projects,
        volumes,
        items,
        archiveRetained: true
      }
    });
    return { jobId, batchId };
  },

  async mutationFinalRemoveBatchStatus(jobId: string): Promise<FinalRemoveBatchStatus> {
    const status = fixtureFinalRemoveJobs.get(jobId);
    if (!status) throw new Error("The fixture final-cleanup job was not found.");
    return status;
  },

  async mutationFinalRemoveBatchStop(jobId: string): Promise<void> {
    const status = fixtureFinalRemoveJobs.get(jobId);
    if (!status || status.result) return;
    fixtureFinalRemoveJobs.set(jobId, {
      progress: { ...status.progress, phase: "interrupted" },
      result: {
        batchId: status.progress.batchId,
        status: "interrupted",
        requestedObjects: status.progress.total,
        deletedObjects: status.progress.completed,
        keptObjects: Math.max(0, status.progress.total - status.progress.completed),
        failedObjects: 0,
        projects: [],
        volumes: [],
        items: [],
        archiveRetained: true
      }
    });
  },

  async mutationRecoveryDashboard(): Promise<MutationRecoveryDashboard> {
    const activeJob = Array.from(fixtureFinalRemoveJobs.entries()).find(([, status]) => !status.result);
    if (activeJob) {
      const [jobId, status] = activeJob;
      return {
        available: true,
        finalRemove: {
          state: "active",
          batchId: status.progress.batchId,
          jobId,
          phase: status.progress.phase,
          message: "A synthetic final-cleanup batch is active."
        },
        message: "Synthetic mutation recovery state is available."
      };
    }
    return {
      available: true,
      finalRemove: {
        state: "idle",
        batchId: null,
        jobId: null,
        phase: null,
        message: "No synthetic final-cleanup batch is active or interrupted."
      },
      message: "Synthetic mutation recovery state is available."
    };
  },

  async mutationActivityLog(_limit = 50): Promise<MutationActivityLog> {
    return {
      enabled: false,
      operations: [],
      items: [],
      backups: [],
      storedEntries: [],
      restorableEntriesTotal: 0,
      storedEntriesTotal: 0,
      message: "The browser preview shows example data only, so it has no past actions to show."
    };
  },

  async mutationLockInspectPath(path: string): Promise<MutationLockInspection> {
    return { path, state: "unavailable" };
  },

  // Review & clean › Delete rehearsal. Nothing here changes an example project.
  async mutationDeleteCheck(plan: OperationPlan, mode: ReviewDeleteMode, backupId: number | null = null): Promise<DeleteCheck> {
    return fixtureDeleteCheck(plan, mode, backupId);
  },

  async mutationDeleteConfirm(request: DeleteConfirmRequest): Promise<DeleteGrant> {
    return fixtureDeleteConfirm(request);
  },

  async mutationDeleteStart(request: DeleteStartRequest): Promise<DeleteSummary> {
    return fixtureDeleteStart(request);
  },

  async mutationBackupFolderCheck(plan: OperationPlan, destination: string): Promise<BackupFolderCheck> {
    return fixtureBackupFolderCheck(plan, destination);
  },

  async mutationRecycleStatus(operationId: number): Promise<RecycleStatusCount[]> {
    const sent = fixtureRecycleSends.get(operationId);
    if (sent === undefined) {
      throw new Error("Code Hangar can't find that Recycle Bin send. Nothing changed.");
    }
    return sent > 0 ? [{ status: "inRecycleBin", count: sent }] : [];
  },

  // The example projects were never edited, so no previous version waits for its file.
  async unlinkedPreviousVersions(): Promise<UnlinkedPreviousVersion[]> {
    return [];
  },

  async deleteUnlinkedPreviousVersion(_snapshotId: number): Promise<UnlinkedPreviousVersionDeleted> {
    throw new Error("The example projects have no previous versions to delete. Nothing changed.");
  },

  // The example projects were never edited, so there are no previous versions to count or delete.
  async projectVersionsSummary(): Promise<ProjectVersionsSummary> {
    return { files: 0, versions: 0, bytes: 0, filesOverHint: 0, hintAt: 20, projects: [] };
  },

  async deleteProjectVersions(_projectId: number | null, _olderThanDays: number | null): Promise<ProjectVersionsCleanup> {
    return { removed: 0, removedBytes: 0, kept: 0, message: "There were no previous versions to delete. Nothing changed." };
  }
};

function fixtureRecoverableSummary(projectId: number, targetNodeId = projectId): RecoverableSummary {
  const projectFiles = files.filter((file) => file.projectId === projectId);
  const safeFiles = projectFiles.filter((file) => !file.isSensitive && !file.protectedLevel);
  const owned = safeFiles.reduce((total, file) => total + (file.body?.length ?? 0), 0);
  const target = files.find((file) => file.nodeId === targetNodeId);
  return {
    targetNodeId,
    projectId,
    targetPath: target?.path ?? projects.find((project) => project.id === projectId)?.path ?? "",
    targetKind: target ? "file" : "project",
    recoverableBytes: {
      owned,
      orphanedOnRemoval: 0,
      total: owned,
      partial: false
    },
    sharedCount: 0,
    protectedCount: projectFiles.filter((file) => file.protectedLevel).length,
    sensitiveCount: projectFiles.filter((file) => file.isSensitive).length,
    partialFootprint: false
  };
}

function fixtureOperationPlan(targetNodeId: number, actionLabel: string): OperationPlan {
  const file = files.find((candidate) => candidate.nodeId === targetNodeId);
  const project = projects.find((candidate) => candidate.id === (file?.projectId ?? targetNodeId)) ?? projects[0];
  const projectFiles = file ? [file] : files.filter((candidate) => candidate.projectId === project.id);
  const safeFiles = projectFiles.filter((candidate) => !candidate.isSensitive && !candidate.protectedLevel);
  const recoverable = fixtureRecoverableSummary(project.id, targetNodeId);
  const items = safeFiles.length > 4 && !file
    ? [{
      nodeId: project.id,
      path: project.path,
      displayName: project.name,
      itemKind: "recursive_dir",
      actionLabel,
      risk: "yellow" as const,
      confidence: "Medium",
      sizeApparent: recoverable.recoverableBytes.total,
      physicalBytes: recoverable.recoverableBytes.total,
      hardlinkGroup: null,
      freesSpace: recoverable.recoverableBytes.total > 0,
      recursiveDir: true,
      childCount: projectFiles.length,
      partial: false
    }]
    : projectFiles.map((candidate) => ({
      nodeId: candidate.nodeId,
      path: candidate.path,
      displayName: candidate.displayName,
      itemKind: "file",
      actionLabel,
      risk: candidate.isSensitive || candidate.protectedLevel ? "black" as const : candidate.path.includes("assets/") ? "orange" as const : "yellow" as const,
      confidence: "Medium",
      sizeApparent: candidate.body?.length ?? 0,
      physicalBytes: candidate.isSensitive || candidate.protectedLevel ? null : candidate.body?.length ?? 0,
      hardlinkGroup: null,
      freesSpace: !candidate.isSensitive && !candidate.protectedLevel,
      recursiveDir: false,
      childCount: 0,
      partial: false
    }));
  return {
    planId: `fixture-preview-${targetNodeId}`,
    schema: "operation_plan/1",
    createdAt: new Date().toISOString(),
    target: {
      nodeId: targetNodeId,
      projectId: project.id,
      kind: file ? "file" : "project",
      path: file?.path ?? project.path,
      displayName: file?.displayName ?? project.name
    },
    actionLabel,
    items,
    recoverableBytes: recoverable.recoverableBytes,
    sharedAssets: [],
    danglingAfter: fixtureDanglingAfter(project, projectFiles),
    sensitiveFiles: projectFiles.filter((candidate) => candidate.isSensitive).map((candidate) => ({
      nodeId: candidate.nodeId,
      path: candidate.path,
      signature: "Name looks like a private file"
    })),
    protectedHits: projectFiles.filter((candidate) => candidate.protectedLevel).map((candidate) => ({
      nodeId: candidate.nodeId,
      path: candidate.path,
      level: candidate.protectedLevel ?? "protected"
    })),
    gitWarnings: project.id === 3 ? [{
      projectId: project.id,
      message: "Local Git metadata was detected. Review local state outside Code Hangar before relying on this review.",
      confidence: "Medium"
    }] : [],
    confidenceSummary: { high: 0, medium: items.length, low: 0, unknown: 0 },
    recommendedAction: "This is a report, not a to-do list. Before you decide, look at files shared with other projects, private or protected files, and folders that weren't fully scanned.",
    readOnlyPreview: true,
    planStale: false,
    partialFootprint: false,
    relationshipEvidenceComplete: true,
    danglingTruncated: false,
    externalServicesUnaffected: true,
    targetFingerprint: `fixture:${targetNodeId}:${items.length}:${recoverable.recoverableBytes.total}`
  };
}

function fixtureRiskReport(plan: OperationPlan): RiskReport {
  const riskCounts = ["green", "yellow", "orange", "red", "black"].map((tier) => {
    const tierItems = plan.items.filter((item) => item.risk === tier);
    return {
      tier: tier as "green" | "yellow" | "orange" | "red" | "black",
      count: tierItems.length,
      physicalBytes: tierItems.reduce((total, item) => total + (item.physicalBytes ?? 0), 0)
    };
  }).filter((row) => row.count > 0);
  return {
    schema: "risk_report/1",
    generatedAt: new Date().toISOString(),
    target: plan.target,
    actionLabel: plan.actionLabel,
    readOnlyPreview: true,
    externalServicesUnaffected: true,
    recoverableBytes: plan.recoverableBytes,
    riskCounts,
    sharedAssets: plan.sharedAssets,
    danglingAfter: plan.danglingAfter,
    relationshipEvidenceComplete: plan.relationshipEvidenceComplete,
    danglingTruncated: plan.danglingTruncated,
    sensitiveFiles: plan.sensitiveFiles,
    protectedHits: plan.protectedHits,
    gitWarnings: plan.gitWarnings,
    confidenceSummary: plan.confidenceSummary,
    recommendedAction: plan.recommendedAction,
    caveats: ["Checking changes nothing: no file was touched.", "Online services are never contacted."]
  };
}

function fileToNavItem(file: FixtureFile): NavItem {
  const partial = visualAcceptanceState === "partial" && file.projectId === projects[0]?.id;
  return {
    id: file.nodeId,
    projectId: file.projectId,
    nodeId: file.nodeId,
    parentNavId: null,
    path: file.path,
    displayPath: file.path,
    displayName: file.displayName,
    itemKind: "file",
    priority: priorityFor(file.path),
    isContext: file.isContext,
    isMarkdown: file.isMarkdown,
    isSensitive: file.isSensitive,
    protectedLevel: file.protectedLevel,
    childCount: 0,
    fullyScanned: !partial,
    collapseDefault: file.path.includes("node_modules") || file.path.startsWith(".git/"),
    scanError: null,
    aggregateApparentBytes: file.body?.length ?? 0,
    aggregateAllocatedBytes: null,
    aggregatePhysicalBytes: file.body?.length ?? 0,
    aggregateBytesPartial: partial,
    cloudOnly: false,
    // Deterministic, spread-out mtimes so the "sort by Date" control is demoable
    // in fixture/dev mode (no real disk timestamps here).
    modifiedAt: String(1_700_000_000 + file.nodeId * 3600),
    children: []
  };
}

function buildTree(items: NavItem[]): NavItem[] {
  const dirs = new Map<string, NavItem>();
  const roots: NavItem[] = [];

  for (const item of items) {
    const parts = item.path.split("/");
    if (parts.length === 1) {
      roots.push(item);
      continue;
    }
    let parentChildren = roots;
    let parentNavId: number | null = null;
    let currentPath = "";
    for (const part of parts.slice(0, -1)) {
      currentPath = currentPath ? `${currentPath}/${part}` : part;
      let dir = dirs.get(currentPath);
      if (!dir) {
        dir = {
          id: -dirs.size - 1,
          projectId: item.projectId,
          nodeId: null,
          parentNavId,
          path: currentPath,
          displayPath: currentPath,
          displayName: part,
          itemKind: "directory",
          priority: 10,
          isContext: false,
          isMarkdown: false,
          isSensitive: false,
          protectedLevel: null,
          childCount: 0,
          fullyScanned: !(visualAcceptanceState === "partial" && item.projectId === projects[0]?.id),
          collapseDefault: currentPath === ".git" || currentPath.includes("node_modules"),
          scanError: null,
          aggregateApparentBytes: 0,
          aggregateAllocatedBytes: null,
          aggregatePhysicalBytes: 0,
          aggregateBytesPartial: visualAcceptanceState === "partial" && item.projectId === projects[0]?.id,
          cloudOnly: false,
          children: []
        };
        dirs.set(currentPath, dir);
        parentChildren.push(dir);
      }
      parentChildren = dir.children;
      parentNavId = dir.id;
    }
    parentChildren.push({ ...item, parentNavId });
  }

  return sortNav(roots);
}

function sortNav(items: NavItem[]): NavItem[] {
  return items
    .map((item) => {
      const children = sortNav(item.children);
      if (item.itemKind !== "directory") {
        return { ...item, childCount: children.length || item.childCount, children };
      }
      const aggregateApparentBytes = children.reduce((total, child) => total + (child.aggregateApparentBytes ?? 0), item.aggregateApparentBytes ?? 0);
      const aggregatePhysicalBytes = children.reduce((total, child) => total + (child.aggregatePhysicalBytes ?? 0), item.aggregatePhysicalBytes ?? 0);
      return {
        ...item,
        childCount: children.length || item.childCount,
        aggregateApparentBytes,
        aggregatePhysicalBytes,
        aggregateBytesPartial: children.some((child) => child.aggregateBytesPartial),
        children
      };
    })
    .sort((left, right) => left.priority - right.priority || left.displayName.localeCompare(right.displayName));
}

function findNavItem(items: NavItem[], id: number): NavItem | null {
  for (const item of items) {
    if (item.id === id) return item;
    const child = findNavItem(item.children, id);
    if (child) return child;
  }
  return null;
}

function findNavPath(items: NavItem[], nodeId: number): NavItem[] {
  for (const item of items) {
    if (item.nodeId === nodeId) return [stripChildren(item)];
    const childPath = findNavPath(item.children, nodeId);
    if (childPath.length) return [stripChildren(item), ...childPath];
  }
  return [];
}

function stripChildren(item: NavItem): NavItem {
  return { ...item, children: [] };
}

function buildFixtureRelationships(): Array<{ sourceNodeId: number; targetNodeId: number; source: NodeRelationship; target: NodeRelationship }> {
  const relationships: Array<{ sourceNodeId: number; targetNodeId: number; source: NodeRelationship; target: NodeRelationship }> = [];
  for (const source of files) {
    if (!source.body || source.isSensitive || source.protectedLevel) continue;
    const rendered = renderMarkdownSafe(source.body);
    for (const link of rendered.links.filter((candidate) => !candidate.isRemote)) {
      const resolved = resolveFixturePath(source.path, link.target);
      const target = resolved ? files.find((file) => file.projectId === source.projectId && file.path === resolved) : null;
      if (!target || target.nodeId === source.nodeId) continue;
      const evidence = link.label ? `${link.label} -> ${link.target}` : link.target;
      relationships.push({
        sourceNodeId: source.nodeId,
        targetNodeId: target.nodeId,
        source: {
          nodeId: source.nodeId,
          projectId: source.projectId,
          path: source.path,
          displayName: source.displayName,
          itemKind: "file",
          kind: "markdown_links_to",
          confidence: "High",
          evidence
        },
        target: {
          nodeId: target.nodeId,
          projectId: target.projectId,
          path: target.path,
          displayName: target.displayName,
          itemKind: "file",
          kind: "markdown_links_to",
          confidence: "High",
          evidence
        }
      });
    }
  }
  return relationships;
}

function buildFixtureRelationshipIssues(): RelationshipIssue[] {
  const issues: RelationshipIssue[] = [];
  for (const source of files) {
    if (!source.body || source.isSensitive || source.protectedLevel) continue;
    const rendered = renderMarkdownSafe(source.body);
    for (const link of rendered.links.filter((candidate) => !candidate.isRemote)) {
      if (link.target.trim().startsWith("#")) continue;
      const resolved = resolveFixturePath(source.path, link.target);
      if (!resolved || files.some((file) => file.projectId === source.projectId && file.path === resolved)) continue;
      const evidence = link.label ? `${link.label} -> ${link.target}` : link.target;
      issues.push({
        nodeId: source.nodeId,
        projectId: source.projectId,
        kind: "unresolved_markdown_link",
        confidence: link.target.includes("..") ? "Low" : "Medium",
        target: link.target,
        evidence
      });
    }
  }
  return issues;
}

function fileToOrphanCandidate(file: FixtureFile): OrphanCandidate | null {
  const lower = file.path.toLowerCase();
  const extension = lower.split(".").pop() ?? "";
  const assetExtensions = new Set(["png", "jpg", "jpeg", "gif", "webp", "svg", "ico", "mp4", "mov", "wav", "mp3", "safetensors", "ckpt", "gguf", "onnx", "zip", "parquet", "csv", "bin"]);
  if (!assetExtensions.has(extension)) return null;
  return {
    nodeId: file.nodeId,
    projectId: file.projectId,
    projectName: projects.find((project) => project.id === file.projectId)?.name ?? "Unknown project",
    path: file.path,
    displayName: file.displayName,
    confidence: lower.includes("unused") || lower.includes("orphan") ? "Medium" : "Low",
    reason: extension === "png" ? "Image with no known links" : "File with no known links",
    physicalBytes: file.body?.length ?? 0,
    footprintPartial: false
  };
}

function buildFixtureDuplicateCandidates(filters: { minSizeBytes?: number; projectId?: number | null; fileKind?: string; currentFileNodeId?: number | null; limit?: number; includeFixtureProjects?: boolean } = {}): DuplicateCandidates["groups"] {
  const currentFile = filters.currentFileNodeId ? files.find((file) => file.nodeId === filters.currentFileNodeId) : null;
  const bySize = new Map<number, FixtureFile[]>();
  for (const file of files) {
    if (file.isSensitive || file.protectedLevel || !file.body || file.body.length < (filters.minSizeBytes ?? 1024)) continue;
    if (filters.includeFixtureProjects === false && !projects.some((project) => project.id === file.projectId && project.source !== "fixture")) continue;
    if (filters.projectId && file.projectId !== filters.projectId) continue;
    if (currentFile && file.body.length !== currentFile.body?.length) continue;
    if (!assetKindMatches(filters.fileKind ?? "all", assetKindForPath(file.path))) continue;
    const lower = file.path.toLowerCase();
    if ([".git/", ".ssh/", "node_modules/", ".venv/", "venv/", "target/", "dist/", "build/", ".cache/", "__pycache__/"].some((part) => lower.includes(part))) continue;
    const group = bySize.get(file.body.length) ?? [];
    group.push(file);
    bySize.set(file.body.length, group);
  }

  let id = 1;
  return [...bySize.entries()]
    .flatMap(([sizeBytes, sameSize]) => {
      const byPartial = new Map<string, FixtureFile[]>();
      for (const file of sameSize) {
        const partial = fixturePartialHash(file.body ?? "");
        const group = byPartial.get(partial) ?? [];
        group.push(file);
        byPartial.set(partial, group);
      }
      return [...byPartial.entries()]
        .filter(([, members]) => members.length > 1)
        .filter(([, members]) => !currentFile || members.some((member) => member.nodeId === currentFile.nodeId))
        .map(([hashPartial, members]) => ({
          id: id++,
          sizeBytes,
          hashPartial,
          confidence: "Medium",
          reason: "Same size and the same first 64 KB, so these are possible duplicates. Compare every byte to be sure.",
          memberCount: members.length,
          physicalBytes: members.reduce((total, member) => total + (member.body?.length ?? 0), 0),
          footprintPartial: false,
          members: members.map((member) => ({
            nodeId: member.nodeId,
            projectId: member.projectId,
            projectName: projects.find((project) => project.id === member.projectId)?.name ?? "Unknown project",
            path: member.path,
            displayName: member.displayName,
            physicalBytes: member.body?.length ?? 0,
            footprintPartial: false
          }))
        }));
    })
    .sort((left, right) => right.sizeBytes - left.sizeBytes || left.members[0].path.localeCompare(right.members[0].path));
}

const LOST_FIXTURE_SIGNALS_NOT_LEFT_ALONE = new Set(["keyword_match", "partial_inventory"]);
const LOST_FIXTURE_SIGNAL_LABELS: Record<string, string> = {
  no_recent_opens: "not opened in Code Hangar",
  no_context: "no project docs",
  git_absent: "not in Git",
  name_markers: "its name suggests old, draft, test or archive",
  partial_inventory: "not fully scanned",
  keyword_match: "matches your search word"
};

/** The same sentence as hangar-db lost_project_reason: counted reasons first, the others apart. */
function lostFixtureReason(signals: string[], confidence: string) {
  const label = (list: string[]) => list.map((signal) => LOST_FIXTURE_SIGNAL_LABELS[signal] ?? "another reason").join(", ");
  const leftAlone = signals.filter((signal) => !LOST_FIXTURE_SIGNALS_NOT_LEFT_ALONE.has(signal));
  const other = signals.filter((signal) => LOST_FIXTURE_SIGNALS_NOT_LEFT_ALONE.has(signal));
  const limit = "It's a reason to look, not a reason to delete.";
  if (leftAlone.length === 0) return `Nothing suggests this project has been left alone. It's listed only because: ${label(other)}. ${limit}`;
  const howSure = confidence === "High" ? "has been left alone" : confidence === "Medium" ? "has very likely been left alone" : "may have been left alone";
  const also = other.length > 0 ? ` Also noted, but not a sign it was left alone: ${label(other)}.` : "";
  return `This project ${howSure}: ${label(leftAlone)}.${also} ${limit}`;
}

function lostFixtureSignals(project: ProjectSummary, projectFiles: FixtureFile[]) {
  const signals: string[] = [];
  if (!recentItems.some((item) => item.projectId === project.id)) signals.push("no_recent_opens");
  if (!projectFiles.some((file) => file.isContext)) signals.push("no_context");
  if (project.id !== 3) signals.push("git_absent");
  if (["old", "draft", "test", "unused", "archive"].some((marker) => `${project.name}/${project.path}`.toLowerCase().includes(marker))) {
    signals.push("name_markers");
  }
  return signals;
}

const NEVER_SHOWN_REASON = "This file's contents are never shown, because Code Hangar always keeps this location hidden (for example, a .ssh folder).";

function isStrongProtectedFixturePath(path: string) {
  const normalized = path.replaceAll("\\", "/").toLowerCase();
  return normalized.startsWith(".ssh/") || normalized.includes("/.ssh/");
}

function assetKindForPath(path: string) {
  const extension = path.toLowerCase().split(".").pop() ?? "";
  if (["png", "jpg", "jpeg", "gif", "webp", "svg", "ico"].includes(extension)) return "image";
  if (["mp4", "mov", "avi", "mkv", "webm"].includes(extension)) return "video";
  if (["wav", "mp3", "flac", "ogg"].includes(extension)) return "media";
  if (["safetensors", "ckpt", "gguf", "onnx", "pt", "pth"].includes(extension)) return "model";
  if (["zip", "7z", "tar", "gz", "parquet", "csv", "bin", "dat"].includes(extension)) return "data";
  return "other";
}

function assetKindMatches(filter: string, candidateKind: string) {
  if (!filter || filter === "all") return true;
  if (filter === "media") return ["image", "video", "media"].includes(candidateKind);
  if (["datasets", "archives", "data"].includes(filter)) return candidateKind === "data";
  if (filter === "models") return candidateKind === "model";
  return filter === candidateKind;
}

function confidenceRank(confidence: string) {
  if (confidence === "High") return 3;
  if (confidence === "Medium") return 2;
  if (confidence === "Low") return 1;
  return 0;
}

function fixturePartialHash(body: string): string {
  let hash = 2166136261;
  for (const character of body.slice(0, 64 * 1024)) {
    hash ^= character.charCodeAt(0);
    hash = Math.imul(hash, 16777619);
  }
  return `fixture-${hash >>> 0}`;
}

function blockedPreview(nodeId: number, projectId: number, path: string, displayName: string, mode: PreviewMode, reason: string, state: FilePreview["state"]): FilePreview {
  // Like the desktop app (hangar-db file_preview_internal), a hidden file still
  // reports its size from the list, so Details and the file tree agree.
  const listed = files.find((file) => file.nodeId === nodeId && file.projectId === projectId);
  return {
    nodeId,
    projectId,
    path,
    displayPath: path,
    displayName,
    mode,
    state,
    fileKind: "unsupported",
    sizeBytes: listed ? listed.body?.length ?? 0 : null,
    truncated: false,
    previewLimitBytes: 2 * 1024 * 1024,
    systemErrorCode: null,
    wasRevealed: false,
    source: null,
    renderedHtml: null,
    blockedReason: reason,
    headings: [],
    links: []
  };
}

function priorityFor(path: string): number {
  const lower = path.toLowerCase();
  if (lower === "readme.md") return -100;
  if (lower === "agents.md") return -95;
  if (lower.includes("/docs/")) return -70;
  if (lower.includes("/prompts/")) return -65;
  if (lower === "package.json") return -55;
  if (lower.endsWith(".md")) return -40;
  return 0;
}

function contextRankFor(path: string, displayName: string): number {
  const lower = path.replaceAll("\\", "/").toLowerCase();
  const name = displayName.toLowerCase();
  const depth = (lower.match(/\//g) ?? []).length;
  if (lower === "readme.md") return 0;
  if (lower === "agents.md") return 1;
  if (lower === "claude.md" || lower === "gemini.md") return 2;
  if (lower.startsWith(".cursor/rules/")) return 4 + depth;
  if (["docs/readme.md", "docs/index.md", "docs/overview.md"].includes(lower)) return 8;
  if (lower.startsWith("docs/")) return 14 + depth;
  if (lower.startsWith("prompts/")) return 20 + depth;
  if (depth === 0 && ["package.json", "pyproject.toml", "cargo.toml", "go.mod", "requirements.txt"].includes(name)) return 24;
  if (name === "readme.md") return 60 + depth;
  if (lower.includes("/docs/")) return 72 + depth;
  if (lower.includes("/prompts/")) return 78 + depth;
  if (["package.json", "pyproject.toml", "cargo.toml", "go.mod", "requirements.txt"].includes(name)) return 86 + depth;
  return 100 + depth;
}

function contextMetadataFor(path: string, displayName: string): { group: string; reason: string } {
  const lower = path.replaceAll("\\", "/").toLowerCase();
  const name = displayName.toLowerCase();
  if (lower === "readme.md") return { group: "Project overview", reason: "The main README is usually the quickest way to understand a project." };
  if (["agents.md", "claude.md", "gemini.md"].includes(lower) || lower.startsWith(".cursor/rules/")) return { group: "Agent instructions", reason: "Instructions for your AI tools and editor: how this project should be worked on." };
  if (lower.startsWith("docs/")) return { group: "Documentation", reason: "Docs near the top of the project usually explain more than the READMEs inside packages." };
  if (lower.startsWith("prompts/")) return { group: "Prompts and workflows", reason: "Prompt and workflow files show how AI work in this project is organized." };
  if (["package.json", "pyproject.toml", "cargo.toml", "go.mod", "requirements.txt"].includes(name)) return { group: "Project manifest", reason: "This file names the project's language, tools and the packages it uses." };
  if (name === "readme.md") return { group: "Nested README", reason: "Nested READMEs can be useful, but repeated package READMEs are lower priority." };
  return { group: "Other project docs", reason: "Another project doc. It usually comes after the main README and the AI tool instructions." };
}

function score(label: string, path: string, projectName: string, projectPath: string, query: string): number {
  const needle = query.trim().toLowerCase();
  if (!needle) return 1;
  const labelLower = label.toLowerCase();
  const pathLower = path.toLowerCase();
  const tokens = needle.split(/\s+/).filter(Boolean);
  if (tokens.length > 1) {
    const fileMatches = (token: string) => labelLower.includes(token) || pathLower.includes(token);
    const context = `${labelLower}\n${pathLower}\n${projectName.toLowerCase()}\n${projectPath.toLowerCase()}`;
    if (!tokens.every((token) => context.includes(token))) return 0;
    const fileTokens = tokens.filter(fileMatches);
    if (fileTokens.length === 0) return 0;
    return Math.max(...fileTokens.map((token) => score(label, path, "", "", token)))
      + (fileTokens.length - 1) * 4
      + (tokens.length - fileTokens.length) * 8;
  }
  if (labelLower === needle) return 100;
  if (labelLower.includes(needle)) return 80;
  if (pathLower.includes(needle)) return 50;
  return fuzzy(pathLower, needle) ? 25 : 0;
}

function fuzzy(value: string, query: string): boolean {
  let index = 0;
  for (const char of value) {
    if (char === query[index]) index += 1;
    if (index === query.length) return true;
  }
  return false;
}

function snippet(body: string, needle: string): string {
  const index = body.toLowerCase().indexOf(needle);
  if (index < 0) return body.slice(0, 140);
  return body.slice(Math.max(0, index - 60), Math.min(body.length, index + needle.length + 80)).replaceAll("\n", " ");
}

function resolveFixturePath(fromPath: string, target: string): string | null {
  const cleanTarget = decodeURIComponent(target.split("#")[0] ?? "").trim();
  if (!cleanTarget || cleanTarget.startsWith("http:") || cleanTarget.startsWith("https:") || cleanTarget.startsWith("//")) return null;
  const parts = cleanTarget.startsWith("/") ? [] : fromPath.split("/").slice(0, -1);
  for (const part of cleanTarget.split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") {
      if (parts.length === 0) return null;
      parts.pop();
    } else {
      parts.push(part);
    }
  }
  return parts.join("/");
}

function escapeForPre(value: string): string {
  return value.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
}

// ---------------------------------------------------------------------------
// Example data that agrees with itself (first-use review, 27 Nov 2026).
//
// Two first-time users found the example projects contradicting themselves: a
// project of a few KB with gigabyte models under File links, badges naming apps
// whose conversations changed files in other projects, the same change shown in
// two projects, and internal names ("Fixture turn diff", fixture-markdown.jsonl)
// on screen. Each example conversation below belongs to the project whose badges
// name its app, and every change it shows is a change to a file that project has,
// in the words that file holds now.
// ---------------------------------------------------------------------------

interface ExampleConversation {
  /** Internal address. Never shown: the title is. */
  path: string;
  projectId: number;
  title: string;
  request: string;
  sourceKind: string;
  sourceLabel: string;
  sessionKind: string;
  /** The answer's "What changed" list, as Markdown lines. */
  answerLines: string[];
  changeSet: () => Omit<SessionChangeSet, "path">;
}

const EXAMPLE_CHECKED_MS = 1_700_000_000_000;

function stillInTheFile(note: string) {
  return { status: "applied", label: "Still in the file", note, observedMs: EXAMPLE_CHECKED_MS };
}

function noRecordedEdits(sourceKind: string): Omit<SessionChangeSet, "path"> {
  return {
    sourceKind,
    coverage: {
      level: "none",
      label: "No recorded file edits",
      note: "You can still read the conversation, but it has no file-edit records Code Hangar can read. Code Hangar doesn't guess what changed."
    },
    files: [],
    editCount: 0,
    addedLines: 0,
    removedLines: 0,
    redactedCount: 0,
    parsedRecords: 6,
    omittedRecords: 0
  };
}

export const EXAMPLE_CONVERSATIONS: readonly ExampleConversation[] = [
  {
    path: "fixture://codex/sessions/link-the-readme.jsonl",
    projectId: 1,
    title: "Link the README to the other pages",
    request: "Link the README to the other pages in this project.",
    sourceKind: "codex_sessions",
    sourceLabel: "Example ChatGPT conversations",
    sessionKind: "ChatGPT",
    answerLines: [
      "- README.md now links to",
      "  - docs/overview.md",
      "  - prompts/system.md",
      "- It also links to missing-note.md, which doesn't exist yet"
    ],
    changeSet: () => ({
      sourceKind: "ChatGPT",
      coverage: {
        level: "full",
        label: "All recorded changes",
        note: "Built from the changes ChatGPT / Codex recorded for each turn. Changes made outside those records, such as by some shell commands, may be missing."
      },
      files: [{
        path: "README.md",
        addedLines: 1,
        removedLines: 1,
        reality: stillInTheFile("README.md still has this line."),
        edits: [{
          source: "ChatGPT turn diff",
          summary: "Recorded file patch",
          provenance: "Recorded in the AI conversation",
          confidence: "observed",
          reality: stillInTheFile("README.md still has this line."),
          request: "Link the README to the other pages in this project.",
          addedLines: 1,
          removedLines: 1,
          hunks: [{
            header: "@@ -11,3 +11,3 @@",
            oldStart: 11,
            newStart: 11,
            lines: [
              { kind: "context", content: "## Links to other pages", oldLine: 11, newLine: 11 },
              { kind: "context", content: "", oldLine: 12, newLine: 12 },
              { kind: "removed", content: "See [overview](docs/overview.md).", oldLine: 13 },
              { kind: "added", content: "See [overview](docs/overview.md), [system prompt](prompts/system.md), and [missing note](missing-note.md).", newLine: 13 }
            ]
          }]
        }]
      }],
      editCount: 1,
      addedLines: 1,
      removedLines: 1,
      redactedCount: 0,
      parsedRecords: 12,
      omittedRecords: 0
    })
  },
  {
    path: "fixture://claude/sessions/no-internet-rule.jsonl",
    projectId: 1,
    title: "Add a no-internet rule for AI tools",
    request: "Add a rule so AI tools never connect to the internet.",
    sourceKind: "claude_code_sessions",
    sourceLabel: "Example Claude conversations",
    sessionKind: "Claude",
    answerLines: ["- AGENTS.md has a new rule: Don't connect to the internet."],
    changeSet: () => ({
      sourceKind: "Claude",
      coverage: {
        level: "direct_edits",
        label: "Direct edits only",
        note: "Built from Claude's Edit, Write, MultiEdit and NotebookEdit actions. Changes made through Bash or other tools can't be seen in these records."
      },
      files: [{
        path: "AGENTS.md",
        addedLines: 1,
        removedLines: 0,
        reality: stillInTheFile("AGENTS.md still has this line."),
        edits: [{
          source: "Claude Edit",
          summary: "Recorded file patch",
          provenance: "Recorded in the AI conversation",
          confidence: "observed",
          reality: stillInTheFile("AGENTS.md still has this line."),
          request: "Add a rule so AI tools never connect to the internet.",
          addedLines: 1,
          removedLines: 0,
          hunks: [{
            header: "@@ -7,2 +7,3 @@",
            oldStart: 7,
            newStart: 7,
            lines: [
              { kind: "context", content: "- Only read files; don't change them.", oldLine: 7, newLine: 7 },
              { kind: "context", content: "- Don't delete or move files.", oldLine: 8, newLine: 8 },
              { kind: "added", content: "- Don't connect to the internet.", newLine: 9 }
            ]
          }]
        }]
      }],
      editCount: 1,
      addedLines: 1,
      removedLines: 0,
      redactedCount: 0,
      parsedRecords: 9,
      omittedRecords: 0
    })
  },
  {
    path: "fixture://opencode/opencode.db#opencode-session=keep-git-read-only",
    projectId: 3,
    title: "Keep the .git folder read-only",
    request: "Should AI tools ever change the .git folder here?",
    sourceKind: "opencode_state",
    sourceLabel: "OpenCode projects and conversations",
    sessionKind: "OpenCode",
    answerLines: ["- Nothing: AGENTS.md already says to read the .git folder and never change it"],
    changeSet: () => noRecordedEdits("OpenCode")
  },
  {
    path: "fixture://omp/sessions/explain-the-readme.jsonl",
    projectId: 3,
    title: "Explain what this README says",
    request: "What does this project's README say?",
    sourceKind: "omp_sessions",
    sourceLabel: "Oh My Pi conversations",
    sessionKind: "Oh My Pi",
    answerLines: ["- Nothing: this conversation only read README.md"],
    changeSet: () => noRecordedEdits("Oh My Pi")
  }
];

export function exampleConversation(path: string): ExampleConversation | undefined {
  return EXAMPLE_CONVERSATIONS.find((conversation) => conversation.path === path);
}

/** A conversation the examples don't know (a test's own path) has no recorded edits. */
function exampleConversationChangeSet(path: string): SessionChangeSet {
  const conversation = exampleConversation(path);
  return { path, ...(conversation ? conversation.changeSet() : noRecordedEdits("Unknown conversation format")) };
}

/** Only the Example Git project uses Git (projectGitStatus), so only it has Git changes. */
function exampleGitChangeSet(projectId: number): SessionChangeSet {
  const path = `git:example-project-${projectId}`;
  if (projectId !== 3 || !projects.some((project) => project.id === 3)) {
    return {
      path,
      sourceKind: "Local Git",
      coverage: { level: "none", label: "No Git", note: "This project doesn't use Git, so there are no Git changes to show." },
      files: [],
      editCount: 0,
      addedLines: 0,
      removedLines: 0,
      redactedCount: 0,
      parsedRecords: 0,
      omittedRecords: 0
    };
  }
  return {
    path,
    sourceKind: "Local Git",
    coverage: {
      level: "full",
      label: "Git changes now",
      note: "Shows changes not yet committed. Commits are compared after you first mark this project as reviewed. New files Git isn't tracking are listed without being opened. Code Hangar never contacts a remote Git server."
    },
    files: [{
      path: "README.md",
      addedLines: 1,
      removedLines: 1,
      reality: null,
      edits: [{
        source: "Git working tree diff",
        summary: "Lines changed since the last commit",
        provenance: "Git status now",
        confidence: "observed",
        reality: null,
        request: null,
        addedLines: 1,
        removedLines: 1,
        hunks: [{
          header: "@@ -1,3 +1,3 @@",
          oldStart: 1,
          newStart: 1,
          lines: [
            { kind: "context", content: "# Example Git project", oldLine: 1, newLine: 1 },
            { kind: "context", content: "", oldLine: 2, newLine: 2 },
            { kind: "removed", content: "This example has a `.git` folder, like a project that uses Git.", oldLine: 3 },
            { kind: "added", content: "This example has a `.git` folder, like a project that uses Git. Code Hangar only reads Git's files on this PC. It never contacts a Git server.", newLine: 3 }
          ]
        }]
      }]
    }],
    editCount: 1,
    addedLines: 1,
    removedLines: 1,
    redactedCount: 0,
    parsedRecords: 1,
    omittedRecords: 0
  };
}

/**
 * What changed for one example project: its conversations' changes plus its Git
 * changes, merged by file, as the desktop app's project recap does.
 */
export function exampleProjectRecap(projectId: number, sessionPaths: string[]): SessionChangeSet {
  const sources = [
    ...sessionPaths.slice(0, 30).map(exampleConversationChangeSet),
    exampleGitChangeSet(projectId)
  ];
  const byPath = new Map<string, SessionChangeSet["files"][number]>();
  for (const source of sources) {
    for (const file of source.files) {
      const existing = byPath.get(file.path);
      byPath.set(file.path, existing
        ? { ...existing, edits: [...existing.edits, ...file.edits], addedLines: existing.addedLines + file.addedLines, removedLines: existing.removedLines + file.removedLines }
        : { ...file, edits: [...file.edits] });
    }
  }
  const files = Array.from(byPath.values());
  const withChanges = sources.filter((source) => source.files.length > 0);
  return {
    path: `recap:example-project-${projectId}`,
    sourceKind: "All sources",
    coverage: withChanges.length > 0
      ? { level: "full", label: "All sources read", note: "Example data: changes from this project's example conversations and, for the Git example, from Git." }
      : { level: "none", label: "No changes found", note: "None of this project's sources recorded a change. That doesn't prove nothing changed." },
    files,
    editCount: files.reduce((total, file) => total + file.edits.length, 0),
    addedLines: files.reduce((total, file) => total + file.addedLines, 0),
    removedLines: files.reduce((total, file) => total + file.removedLines, 0),
    redactedCount: 0,
    parsedRecords: sources.reduce((total, source) => total + source.parsedRecords, 0),
    omittedRecords: 0
  };
}

/**
 * File links for an example project, built like the desktop graph map
 * (hangar-db project_graph_map): the project itself, its model, workflow and cache
 * files (the examples have none) and the links its docs can't resolve. Its sizes
 * are the example's own, so they agree with Disk space.
 */
function exampleGraphMap(project: ProjectSummary, limit: number): GraphMap {
  const projectFiles = files.filter((file) => file.projectId === project.id && !file.isSensitive && !file.protectedLevel);
  const projectNode = {
    nodeId: project.id, projectId: project.id, path: project.path, displayName: project.name,
    itemKind: "project", graphKind: "project", confidence: "High", details: [],
    physicalBytes: null, protectedOrSensitive: false, sharedProjectIds: [project.id]
  };
  const assetNodes = projectFiles
    .filter((file) => assetKindForPath(file.path) === "model" || /(^|\/)workflows?\//i.test(file.path))
    .map((file) => ({
      nodeId: file.nodeId, projectId: project.id, path: file.path, displayName: file.displayName,
      itemKind: "file", graphKind: assetKindForPath(file.path) === "model" ? "model:checkpoint" : "workflow", confidence: "High", details: [],
      physicalBytes: file.body?.length ?? 0, protectedOrSensitive: false, sharedProjectIds: [project.id]
    }));
  const nodes = [projectNode, ...assetNodes];
  const issues = buildFixtureRelationshipIssues()
    .filter((issue) => issue.projectId === project.id)
    .map((issue) => ({
      nodeId: issue.nodeId,
      projectId: issue.projectId,
      sourcePath: files.find((file) => file.nodeId === issue.nodeId)?.path ?? null,
      kind: issue.kind,
      confidence: issue.confidence,
      target: issue.target,
      evidence: issue.evidence
    }));
  return {
    projectId: project.id,
    nodes: nodes.slice(0, limit),
    edges: [],
    issues,
    totalNodes: nodes.length,
    totalEdges: 0,
    totalIssues: issues.length,
    partial: false
  };
}

/**
 * The cleanup check's links, as the desktop plan builds them (hangar-plan
 * dangling_after): links inside the checked files that are broken already, and
 * links from other files of the project into the checked files, which removing
 * them would break.
 */
function fixtureDanglingAfter(project: ProjectSummary, targetFiles: FixtureFile[]): OperationPlan["danglingAfter"] {
  const targetIds = new Set(targetFiles.map((file) => file.nodeId));
  const alreadyBroken = buildFixtureRelationshipIssues()
    .filter((issue) => issue.projectId === project.id && targetIds.has(issue.nodeId))
    .map((issue) => ({
      referrerNodeId: issue.nodeId,
      path: files.find((candidate) => candidate.nodeId === issue.nodeId)?.path ?? "",
      missingPath: issue.target,
      confidence: issue.confidence,
      projectId: project.id,
      projectName: project.name,
      dependencyKind: issue.kind,
      crossProject: false
    }));
  const wouldBreak = buildFixtureRelationships()
    .filter((link) => link.target.projectId === project.id && targetIds.has(link.targetNodeId) && !targetIds.has(link.sourceNodeId))
    .map((link) => ({
      referrerNodeId: link.sourceNodeId,
      path: link.source.path,
      missingPath: link.target.path,
      confidence: link.source.confidence,
      projectId: project.id,
      projectName: project.name,
      dependencyKind: "markdown_link",
      crossProject: false
    }));
  return [...alreadyBroken, ...wouldBreak];
}
