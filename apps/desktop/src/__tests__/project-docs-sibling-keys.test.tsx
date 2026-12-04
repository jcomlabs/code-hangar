import { isValidElement, type ReactElement, type ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";

import type { ContextFile, ProjectSummary } from "../types";

/**
 * Regression: Project docs showed the "About this project" card two, three,
 * six times, one more on every refresh. ProjectSummaryCard and CommentsPanel
 * were siblings both keyed by project.id. With a duplicate key React's child
 * reconciler lost track of the old card on each re-render: it mounted a new
 * one and never removed the old DOM.
 *
 * The desktop tests run in Node without a DOM, so ProjectContextHome is called
 * as a plain function (its two hooks stubbed) and the element tree it returns
 * is checked: no two siblings may share a key.
 */
vi.mock("react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react")>();
  return {
    ...actual,
    useState: <T,>(initial: T | (() => T)) => [typeof initial === "function" ? (initial as () => T)() : initial, () => undefined],
    useMemo: <T,>(factory: () => T) => factory()
  };
});

const { ProjectContextHome } = await import("../views/ProjectHomeViews");

const project: ProjectSummary = { id: 7, name: "Sample", path: "C:\\Work\\Sample", source: "scan", contextCount: 1, pinned: false, scanState: "scanned" };
const files = [{
  nodeId: 70,
  projectId: 7,
  path: "C:\\Work\\Sample\\README.md",
  displayName: "README.md",
  contextGroup: "Readme",
  recommended: true,
  recommendationReason: "Explains the project."
}] as unknown as ContextFile[];

function duplicateSiblingKeys(node: ReactNode, found: string[] = []): string[] {
  if (Array.isArray(node)) {
    const seen = new Set<string>();
    for (const child of node) {
      if (isValidElement(child) && child.key != null) {
        if (seen.has(child.key)) found.push(child.key);
        seen.add(child.key);
      }
    }
    node.forEach((child) => duplicateSiblingKeys(child, found));
    return found;
  }
  if (isValidElement(node)) {
    duplicateSiblingKeys((node as ReactElement<{ children?: ReactNode }>).props.children, found);
  }
  return found;
}

describe("Project docs page", () => {
  it.each([false, true])("never gives two siblings the same key (connector build: %s)", (connectorBuild) => {
    const tree = ProjectContextHome({
      project,
      files,
      scanState: "scanned",
      scanAction: null,
      overlapWarning: null,
      onOpen: () => undefined,
      onContextMenu: () => undefined,
      onOpenFiles: () => undefined,
      connectorBuild
    });
    expect(duplicateSiblingKeys(tree)).toEqual([]);
  });
});
