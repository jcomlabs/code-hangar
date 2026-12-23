import { createElement } from "react";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import {
  FILE_LINKS_NONE_SAVED,
  FILE_LINKS_NOTICE_FOLDERS_SHOWN,
  FILE_LINKS_ROW_OUT_OF_DATE,
  fileLinksOutOfDateNotice,
  outOfDateProjectIds,
  ProjectConnectionsHome
} from "../views/ProjectHomeViews";
import { INSPECTOR_LINKS_OUT_OF_DATE, InspectorView } from "../views/InspectorView";
import { clearFileLinksFilterRequest, requestFileLinksFilter } from "../projectFlow";
import { mergeBatchOutOfDateScans } from "../graphMapExpansion";
import type { FilePreview, GraphMap, NodeRelationships, OutOfDateLinkScan } from "../types";

/**
 * File links used to refuse every link while any project folder wasn't up to date;
 * with many folders out of date the page stayed empty. It now shows the links as
 * last saved, names each folder with its reason, offers Re-scan only where it helps,
 * marks the rows of those folders' projects and never offers space you could free.
 */
const workflow = {
  nodeId: 31,
  projectId: 7,
  path: "workflows/flow.json",
  displayName: "flow.json",
  itemKind: "file",
  graphKind: "workflow",
  confidence: "High",
  details: [],
  physicalBytes: 2048,
  protectedOrSensitive: false,
  sharedProjectIds: [7]
};
const model = {
  ...workflow,
  nodeId: 32,
  path: "models/base.safetensors",
  displayName: "base.safetensors",
  graphKind: "model:checkpoint",
  physicalBytes: 4_000_000
};

function scan(scanRootId: number, projectId: number | null, reason: OutOfDateLinkScan["reason"], extra: Partial<OutOfDateLinkScan> = {}): OutOfDateLinkScan {
  return {
    scanRootId,
    projectId,
    name: `Folder ${scanRootId}`,
    reason,
    detail: null,
    rescanHelps: reason === "changed" || reason === "not_fully_scanned",
    ...extra
  };
}

function mapWith(outOfDateScans?: OutOfDateLinkScan[], partial = false): GraphMap {
  return {
    projectId: 7,
    nodes: [workflow, model],
    edges: [],
    issues: [],
    totalNodes: 2,
    totalEdges: 0,
    totalIssues: 0,
    partial,
    outOfDateScans
  };
}

const preview = {
  nodeId: 31,
  projectId: 7,
  path: "C:\\Work\\Sample\\workflows\\flow.json",
  displayPath: "workflows/flow.json",
  displayName: "flow.json",
  mode: "rendered",
  state: "ready",
  fileKind: "json",
  truncated: false,
  previewLimitBytes: 1000,
  wasRevealed: false,
  headings: [],
  links: []
} as unknown as FilePreview;

function link(projectId: number) {
  return { nodeId: 32, projectId, path: "models/base.safetensors", displayName: "base.safetensors", itemKind: "file", kind: "workflow_references_model", confidence: "High", evidence: null };
}

function render(graphMap: GraphMap, options: { onRescan?: (ids: number[]) => void; relationships?: NodeRelationships | null; withPreview?: boolean; scanning?: number[] } = {}) {
  const shownPreview = options.withPreview ? preview : null;
  return renderToStaticMarkup(createElement(ProjectConnectionsHome, {
    preview: shownPreview,
    relationships: options.relationships ?? null,
    relationshipsMembership: shownPreview && options.relationships ? `${shownPreview.projectId}:${shownPreview.nodeId}` : null,
    relationshipsLoading: false,
    graphMap,
    graphMapLoading: false,
    graphMapError: null,
    graphMapExpansion: { status: "idle", loadedItems: 2, totalItems: 2, message: null },
    onExpandGraphMap: vi.fn(),
    onPauseGraphMap: vi.fn(),
    onContinueGraphMap: vi.fn(),
    onRescanOutOfDate: options.onRescan,
    scanningRootIds: options.scanning,
    onOpen: vi.fn(),
    onContextMenu: vi.fn()
  }));
}

function renderFilter(filter: "orphans" | "assets", graphMap: GraphMap) {
  requestFileLinksFilter(filter);
  try {
    return render(graphMap);
  } finally {
    clearFileLinksFilterRequest();
  }
}

const marks = (html: string) => html.split(`· ${FILE_LINKS_ROW_OUT_OF_DATE}`).length - 1;

describe("File links while some project folders aren't up to date", () => {
  it("says nothing when every folder is up to date", () => {
    expect(fileLinksOutOfDateNotice(undefined)).toBeNull();
    expect(fileLinksOutOfDateNotice([])).toBeNull();
    const html = render(mapWith([]), { onRescan: vi.fn() });
    expect(html).not.toContain("may be out of date");
    expect(html).toContain("flow.json");
  });

  it("names each folder once with its own reason, in plain words", () => {
    const notice = fileLinksOutOfDateNotice([
      scan(1, 7, "changed"),
      scan(2, 8, "not_fully_scanned"),
      scan(2, 8, "not_fully_scanned"),
      scan(3, null, "part_unreadable", { detail: "data/raw has more items than Code Hangar reads in one scan." }),
      scan(4, null, "part_unreadable"),
      scan(5, null, "missing")
    ]);
    expect(notice?.text).toBe("5 project folders aren’t up to date, so some links here may be out of date.");
    expect(notice?.folders.map((folder) => `${folder.name}: ${folder.why}`)).toEqual([
      "Folder 1: changed since its last scan.",
      "Folder 2: its last scan didn’t finish.",
      "Folder 3: data/raw has more items than Code Hangar reads in one scan. Scanning again reads it the same way, so links from that part stay unknown.",
      "Folder 4: Code Hangar couldn’t read part of it. Scanning again reads it the same way, so links from that part stay unknown.",
      "Folder 5: folder not found. Scanning again won’t help: check whether it was moved, or remove it in Settings › Project folders."
    ]);
    // Re-scan only where it helps.
    expect(notice?.scanRootIds).toEqual([1, 2]);
    expect(notice?.buttonLabel).toBe("Re-scan 2 folders");
    expect(fileLinksOutOfDateNotice([scan(1, 7, "changed")])).toMatchObject({
      text: "1 project folder isn’t up to date, so some links here may be out of date.",
      buttonLabel: "Re-scan Folder 1",
      scanRootIds: [1]
    });
    // No exclamation marks in the new words.
    expect(JSON.stringify(notice)).not.toContain("!");
    expect(outOfDateProjectIds([scan(1, 7, "changed"), scan(3, null, "missing")])).toEqual(new Set([7]));
  });

  it("offers no Re-scan when scanning again can't help, and says what can", () => {
    const notice = fileLinksOutOfDateNotice([scan(5, null, "missing"), scan(3, null, "part_unreadable")]);
    expect(notice?.buttonLabel).toBeNull();
    expect(notice?.scanRootIds).toEqual([]);
    const html = render(mapWith([scan(5, null, "missing")]), { onRescan: vi.fn() });
    expect(html).toContain("check whether it was moved, or remove it in Settings › Project folders");
    expect(html).not.toContain("Re-scan");
  });

  it("offers Re-scan for a file Windows didn't let it read, with a tail that says when it helps", () => {
    const locked = scan(6, 9, "part_unreadable", {
      detail: "notes.md couldn’t be read: Windows didn’t allow it, or it changed while being read.",
      rescanHelps: true
    });
    const notice = fileLinksOutOfDateNotice([locked]);
    expect(notice?.folders[0].why).toBe(
      "notes.md couldn’t be read: Windows didn’t allow it, or it changed while being read. If another program had it open or it was still changing, scanning again may read it. If its permissions don’t let Code Hangar open it, it stays unread."
    );
    // The same recorded text covers a permission denial, which a re-scan reads the same way:
    // the tail never promises that scanning again will read it.
    expect(notice?.folders[0].why).not.toContain("Once no other program");
    expect(notice?.folders[0].why).not.toContain("the same way");
    expect(notice?.buttonLabel).toBe("Re-scan Folder 6");
    expect(notice?.scanRootIds).toEqual([6]);
    const html = render(mapWith([locked]), { onRescan: vi.fn() });
    expect(html).toContain("Re-scan Folder 6");
  });

  it("says a folder is being scanned now instead of offering to re-scan it", () => {
    const notice = fileLinksOutOfDateNotice([scan(2, 8, "not_fully_scanned"), scan(1, 7, "changed")], [2]);
    expect(notice?.folders[0].why).toBe("being scanned now.");
    expect(notice?.scanRootIds).toEqual([1]);
    expect(notice?.buttonLabel).toBe("Re-scan Folder 1");
    const html = render(mapWith([scan(2, 8, "not_fully_scanned")]), { onRescan: vi.fn(), scanning: [2] });
    expect(html).toContain("being scanned now.");
    expect(html).not.toContain("Re-scan");
  });

  it("names at most a few folders, then says how many more", () => {
    const many = Array.from({ length: FILE_LINKS_NOTICE_FOLDERS_SHOWN + 3 }, (_, index) => scan(index + 1, null, "changed"));
    const html = render(mapWith(many), { onRescan: vi.fn() });
    expect(html).toContain(`${FILE_LINKS_NOTICE_FOLDERS_SHOWN + 3} project folders aren’t up to date`);
    expect(html).toContain("and 3 more.");
    expect(html).toContain(`Re-scan ${FILE_LINKS_NOTICE_FOLDERS_SHOWN + 3} folders`);
  });

  it("shows the links with the notice at the top", () => {
    const html = render(mapWith([scan(1, 9, "changed"), scan(2, 10, "not_fully_scanned")]), { onRescan: vi.fn() });
    expect(html).toContain("2 project folders aren’t up to date, so some links here may be out of date.");
    expect(html).toContain("Re-scan 2 folders");
    expect(html).toContain("flow.json");
    expect(html).toContain("base.safetensors");
    expect(html.indexOf("some links here may be out of date")).toBeLessThan(html.indexOf("flow.json"));
    // These rows' own project is up to date, so they carry no mark.
    expect(marks(html)).toBe(0);
  });

  it("leaves the button out where scanning isn't offered", () => {
    const html = render(mapWith([scan(1, 9, "changed")]));
    expect(html).toContain("1 project folder isn’t up to date");
    expect(html).not.toContain("Re-scan");
  });

  it("doesn't repeat this project's own partial-scan warning under the notice", () => {
    expect(render(mapWith([scan(1, 7, "not_fully_scanned")], true))).not.toContain("This project wasn’t fully scanned");
    expect(render(mapWith([scan(1, 9, "changed")], true))).toContain("This project wasn’t fully scanned");
  });

  it("marks rows whose own project folder isn't up to date", () => {
    const relationships: NodeRelationships = { nodeId: 31, projectId: 7, outgoing: [link(7)], incoming: [], issues: [] };
    const html = render(mapWith([scan(1, 7, "changed")]), { onRescan: vi.fn(), withPreview: true, relationships });
    // The workflow and model rows and the open file's link all belong to project 7.
    expect(marks(html)).toBe(3);
  });

  it("marks a link by either end: the open file's project or the linked file's", () => {
    // The open file is in out-of-date project 7 and links to a model in up-to-date project 8.
    const outgoing: NodeRelationships = { nodeId: 31, projectId: 7, outgoing: [link(8)], incoming: [], issues: [] };
    const fromStale = render(mapWith([scan(1, 7, "changed")]), { withPreview: true, relationships: outgoing });
    // Two graph rows (project 7) plus the outgoing link.
    expect(marks(fromStale)).toBe(3);
    // The open file is up to date; a file in out-of-date project 9 links to it.
    const incoming: NodeRelationships = { nodeId: 31, projectId: 7, outgoing: [], incoming: [link(9)], issues: [] };
    const toCurrent = render(mapWith([scan(1, 9, "changed")]), { withPreview: true, relationships: incoming });
    expect(marks(toCurrent)).toBe(1);
  });

  it("never says a file has no links from links that were never worked out", () => {
    const empty: NodeRelationships = { nodeId: 31, projectId: 7, outgoing: [], incoming: [], issues: [] };
    const stale = render(mapWith([scan(1, 9, "not_fully_scanned")]), { withPreview: true, relationships: empty });
    expect(stale).toContain(FILE_LINKS_NONE_SAVED);
    expect(stale).not.toContain("No links found for this file.");
    const calm = render(mapWith([]), { withPreview: true, relationships: empty });
    expect(calm).toContain("No links found for this file.");
    expect(calm).not.toContain(FILE_LINKS_NONE_SAVED);
  });

  it("never offers space you could free while folders aren't up to date", () => {
    // Models with no known links: the total depends on links.
    expect(renderFilter("orphans", mapWith([]))).toContain("could be freed after you check them");
    const staleOrphans = renderFilter("orphans", mapWith([scan(1, 7, "not_fully_scanned")]));
    expect(staleOrphans).toContain("base.safetensors");
    expect(staleOrphans).toContain("but some links here may be out of date. Re-scan first to see how much space could be freed.");
    expect(staleOrphans).not.toContain("could be freed after you check them");
    // Biggest items: the total depends on which project shares a file.
    expect(renderFilter("assets", mapWith([]))).toContain("could be freed after you check them");
    const staleAssets = renderFilter("assets", mapWith([scan(1, 9, "changed")]));
    expect(staleAssets).toContain("base.safetensors");
    expect(staleAssets).toContain("Re-scan first to see how much space could be freed.");
    expect(staleAssets).not.toContain("could be freed after you check them");
  });
});

describe("File links after the first load", () => {
  it("holds back and marks links the one-file read says are as last saved, whatever the map said", () => {
    const empty: NodeRelationships = { nodeId: 31, projectId: 7, outgoing: [], incoming: [], issues: [], asLastSaved: true };
    const html = render(mapWith([]), { withPreview: true, relationships: empty });
    expect(html).toContain(FILE_LINKS_NONE_SAVED);
    expect(html).not.toContain("No links found for this file.");
    const linked: NodeRelationships = { nodeId: 31, projectId: 7, outgoing: [link(8)], incoming: [], issues: [], asLastSaved: true };
    expect(marks(render(mapWith([]), { withPreview: true, relationships: linked }))).toBe(1);
  });

  it("keeps the notice on a Load all items batch: unfinished scans from the batch, disk findings from the first load", () => {
    const first = [scan(1, 7, "changed"), scan(2, 8, "not_fully_scanned"), scan(5, null, "missing"), scan(6, null, "unreachable")];
    const batch = { ...mapWith([scan(3, 9, "not_fully_scanned"), scan(5, null, "not_fully_scanned")]), foldersChecked: false };
    expect(mergeBatchOutOfDateScans(first, batch)?.map((entry) => `${entry.scanRootId}:${entry.reason}`)).toEqual([
      "3:not_fully_scanned",
      "5:missing",
      "1:changed",
      "6:unreachable"
    ]);
    // A scan that started after the first load still shows up on the batch.
    expect(mergeBatchOutOfDateScans([], batch)?.length).toBe(2);
    // A full read (folders looked at) replaces the list.
    expect(mergeBatchOutOfDateScans(first, { ...mapWith([]), foldersChecked: true })).toEqual([]);
  });

  it("says a folder that can't be opened is not 'not found'", () => {
    const notice = fileLinksOutOfDateNotice([scan(6, null, "unreachable")]);
    expect(notice?.folders[0].why).toBe("Code Hangar can’t open this folder right now. Check that its drive is connected and that you can open it, then re-scan it.");
    expect(notice?.folders[0].why).not.toContain("not found");
    expect(notice?.buttonLabel).toBeNull();
  });
});

describe("File details while some project folders aren't up to date", () => {
  function inspector(mayBeOutOfDate: boolean) {
    const relationships: NodeRelationships = { nodeId: 31, projectId: 7, outgoing: [link(7)], incoming: [link(7)], issues: [] };
    return renderToStaticMarkup(createElement(InspectorView, {
      preview,
      folderExplanation: null,
      gitStatus: null,
      relationships,
      relationshipsLoading: false,
      relationshipsMayBeOutOfDate: mayBeOutOfDate,
      previewOrphanStatus: null,
      advancedMode: false,
      selectedProject: null,
      mutationAvailable: false,
      mutationLockLoading: false,
      mutationLockInspection: null,
      duplicateLoading: false,
      fileOrphanLoading: false,
      inspectCurrentFileDuplicates: vi.fn(),
      evaluateCurrentFileOrphan: vi.fn(),
      inspectCurrentFileLock: vi.fn(),
      setPlanTargetNode: vi.fn(),
      setOperationPlan: vi.fn(),
      setRiskReport: vi.fn(),
      showReview: vi.fn(),
      setStatusText: vi.fn(),
      openNode: vi.fn()
    }));
  }

  it("says the links listed may be out of date, both ways", () => {
    const stale = inspector(true);
    expect(stale.split(INSPECTOR_LINKS_OUT_OF_DATE).length - 1).toBe(2);
    expect(inspector(false)).not.toContain(INSPECTOR_LINKS_OUT_OF_DATE);
  });
});

describe("the refusing reads stay where decisions are made", () => {
  const main = readFileSync(new URL("../../src-tauri/src/main.rs", import.meta.url), "utf8") as string;
  const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;

  it("only the page's own commands read links tolerantly", () => {
    expect(main).toContain("hangar_api::project_graph_map_for_display(&app_state, project_id, limit, check_folders)");
    expect(main).toContain("hangar_api::node_relationships_for_display(&app_state, project_id, node_id)");
    // Space you could free still goes through the refusing summaries.
    expect(main).not.toMatch(/recoverable_summary[^;]*for_display/);
  });

  it("reads the open file's links again after a scan, and batches keep the first load's list", () => {
    const refresh = app.slice(app.indexOf("const refreshAfterScanFinish = useCallback"), app.indexOf("setFootprintRevision((current) => current + 1);"));
    expect(refresh).toContain("relationshipsGenerationRef.current += 1;");
    expect(refresh).toContain("setRelationshipsMembership(null);");
    // The file details keep their links while the person is on another tab.
    expect(refresh).not.toContain("setRelationships(null);");
    const load = app.slice(app.indexOf("const loadRelationshipsInBackground = useCallback"), app.indexOf("const loadRelationshipsInBackground = useCallback") + 1200);
    expect(load).toContain("if (generation !== relationshipsGenerationRef.current) return;");
    expect(app).toContain("await api.projectGraphMap(projectId, nextLimit, false);");
    expect(app).toContain("mergeBatchOutOfDateScans(currentMap.outOfDateScans, batch)");
    expect(app).toContain("relationships?.asLastSaved === true");
  });
});
