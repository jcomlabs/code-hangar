import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import {
  openFileIssuesMissingFromProjectList,
  openFileIssuesPointer,
  PROJECT_LINKS_CLEAN_NOTE,
  ProjectConnectionsHome
} from "../views/ProjectHomeViews";
import type { FilePreview, GraphMap, NodeRelationships } from "../types";

/**
 * File links must not contradict itself: the project-wide list can say
 * "✓ No broken or unclear links…" while "Links in the open file" says
 * "1 broken or unclear" (README.md linking to nope.md), because the project list
 * is built from workflows, models and caches, and a document's own links are
 * checked file by file. While the open file's links load, the line must not read
 * "links to 0 · 0 broken" as if that were the answer.
 */
const map: GraphMap = {
  projectId: 7,
  nodes: [],
  edges: [],
  issues: [],
  totalNodes: 1,
  totalEdges: 0,
  totalIssues: 0,
  partial: false
};

const preview = {
  nodeId: 21,
  projectId: 7,
  path: "C:\\Work\\Sample\\README.md",
  displayPath: "README.md",
  displayName: "README.md",
  mode: "rendered",
  state: "ready",
  fileKind: "markdown",
  truncated: false,
  previewLimitBytes: 1000,
  wasRevealed: false,
  headings: [],
  links: []
} as unknown as FilePreview;

const brokenLink = { nodeId: 21, projectId: 7, kind: "unresolved_markdown_link", confidence: "Medium", target: "nope.md" };

function render(options: { relationships: NodeRelationships | null; loading: boolean; graphMap?: GraphMap }) {
  return renderToStaticMarkup(createElement(ProjectConnectionsHome, {
    preview,
    relationships: options.relationships,
    relationshipsMembership: options.relationships ? "7:21" : null,
    relationshipsLoading: options.loading,
    graphMap: options.graphMap ?? map,
    graphMapLoading: false,
    graphMapError: null,
    graphMapExpansion: { status: "idle", loadedItems: 1, totalItems: 1, message: null },
    onExpandGraphMap: vi.fn(),
    onPauseGraphMap: vi.fn(),
    onContinueGraphMap: vi.fn(),
    onOpen: vi.fn(),
    onContextMenu: vi.fn()
  }));
}

describe("File links agrees with itself", () => {
  it("never shows the project-wide check mark next to an open file with a broken link", () => {
    const html = render({ relationships: { nodeId: 21, projectId: 7, outgoing: [], incoming: [], issues: [brokenLink] }, loading: false });
    expect(html).toContain("1 broken or unclear");
    expect(html).not.toContain(PROJECT_LINKS_CLEAN_NOTE);
    expect(html).not.toContain("No broken or unclear links");
    expect(html).toContain("README.md has 1 broken or unclear link that isn’t in this list. See Links in the open file below.");
  });

  it("says what the project-wide list covers when it is clean", () => {
    const html = render({ relationships: { nodeId: 21, projectId: 7, outgoing: [], incoming: [], issues: [] }, loading: false });
    expect(html).toContain(PROJECT_LINKS_CLEAN_NOTE);
    expect(PROJECT_LINKS_CLEAN_NOTE).toContain("Links inside documents are checked file by file");
    expect(html).not.toContain("No broken or unclear links,");
    expect(html).not.toContain("isn’t in this list");
  });

  it("doesn't point twice at a link the project-wide list already shows", () => {
    const listed: GraphMap = { ...map, issues: [{ ...brokenLink }] };
    expect(openFileIssuesMissingFromProjectList(listed.issues, [brokenLink])).toEqual([]);
    const html = render({ relationships: { nodeId: 21, projectId: 7, outgoing: [], incoming: [], issues: [brokenLink] }, loading: false, graphMap: listed });
    expect(html).not.toContain("isn’t in this list");
    expect(openFileIssuesPointer("a.md", 2)).toBe("a.md has 2 broken or unclear links that aren’t in this list. See Links in the open file below.");
    expect(openFileIssuesPointer("a.md", 0)).toBeNull();
  });

  it("says Checking while the open file's links load, never zeros", () => {
    const html = render({ relationships: null, loading: true });
    expect(html).toContain("Checking links…");
    expect(html).not.toContain("links to 0");
    expect(html).not.toContain("0 broken or unclear");
  });
});
