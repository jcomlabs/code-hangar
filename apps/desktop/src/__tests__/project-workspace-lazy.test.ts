import { createElement, type ComponentProps } from "react";
import { renderToString } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import ts from "typescript";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { existsSync, readFileSync } from "node:fs";

const loading = vi.hoisted(() => ({ module: vi.fn() }));
vi.mock("../views/ProjectCenterView", () => {
  loading.module();
  return { ProjectCenterView: ({ projectView }: { projectView: string }) => createElement("div", { "data-project-view": projectView }, "Loaded project reader") };
});

function staticSourceModules(entry: URL): Set<string> {
  const visited = new Set<string>();
  const visit = (file: URL) => {
    if (visited.has(file.href)) return;
    visited.add(file.href);
    const parsed = ts.createSourceFile(file.href, readFileSync(file, "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    for (const statement of parsed.statements) {
      if (!ts.isImportDeclaration(statement) && !ts.isExportDeclaration(statement)) continue;
      if (ts.isImportDeclaration(statement)) {
        if (statement.importClause?.isTypeOnly) continue;
        const clause = statement.importClause;
        if (clause && !clause.name && clause.namedBindings && ts.isNamedImports(clause.namedBindings) && clause.namedBindings.elements.every((item) => item.isTypeOnly)) continue;
      } else if (statement.isTypeOnly) continue;
      const specifier = statement.moduleSpecifier;
      if (!specifier || !ts.isStringLiteral(specifier) || !specifier.text.startsWith(".") || /\.css$/.test(specifier.text)) continue;
      const candidates = [specifier.text, `${specifier.text}.ts`, `${specifier.text}.tsx`, `${specifier.text}/index.ts`, `${specifier.text}/index.tsx`];
      const target = candidates.map((candidate) => new URL(candidate, file)).find((candidate) => /\.[tj]sx?$/.test(candidate.pathname) && existsSync(candidate));
      if (target) visit(target);
    }
  };
  visit(entry);
  return visited;
}

describe("project workspace runtime boundary", () => {
  it("does not load reader code on wrapper import, displays an accessible fallback and forwards fresh props after loading", async () => {
    const { DeferredProjectCenterView } = await import("../views/DeferredProjectCenterView");
    expect(loading.module).not.toHaveBeenCalled();
    const props = { projectView: "files" } as ComponentProps<typeof DeferredProjectCenterView>;
    const pending = renderToString(createElement(DeferredProjectCenterView, props));
    expect(pending).toContain('role="status"');
    expect(pending).toContain('aria-label="Opening the project view"');
    // Same claim in plain words: loading the reader keeps the selection and the unsaved changes.
    expect(pending).toContain("Your selected project and unsaved changes stay as they are");
    await vi.dynamicImportSettled();
    expect(loading.module).toHaveBeenCalledOnce();
    expect(renderToString(createElement(DeferredProjectCenterView, props))).toContain('data-project-view="files"');
    expect(renderToString(createElement(DeferredProjectCenterView, { ...props, projectView: "context" }))).toContain('data-project-view="context"');
    expect(loading.module).toHaveBeenCalledOnce();
  });

  it("keeps the complete reader/editor subtree out of the application's static startup graph", () => {
    const initial = staticSourceModules(new URL("../main.tsx", import.meta.url));
    expect([...initial].some((file) => file.endsWith("/views/DeferredProjectCenterView.tsx"))).toBe(true);
    expect([...initial].some((file) => file.endsWith("/projectSidebarSummary.ts"))).toBe(true);
    for (const deferred of ["ProjectCenterView.tsx", "ProjectHomeViews.tsx", "ProjectCliShortcut.tsx", "RecapView.tsx", "PreviewPane.tsx", "ValueEditor.tsx", "CorrectionChecks.tsx", "PreviousVersions.tsx"]) {
      expect([...initial].some((file) => file.endsWith(`/${deferred}`)), deferred).toBe(false);
    }
    expect([...initial].some((file) => file.includes("/qa/"))).toBe(false);
  });

  it("preserves one lazy component identity and the untouched real reader entry for QA", () => {
    const wrapper = readFileSync(new URL("../views/DeferredProjectCenterView.tsx", import.meta.url), "utf8") as string;
    expect(wrapper.indexOf("const ProjectCenterContent = lazy(")).toBeLessThan(wrapper.indexOf("export function DeferredProjectCenterView"));
    expect(wrapper).toContain('<ProjectCenterContent {...props} />');
    expect(wrapper).not.toContain("key=");
    const qa = readFileSync(new URL("../../qa/NativeMarkdownHarness.tsx", import.meta.url), "utf8") as string;
    expect(qa).toContain('import { ProjectCenterView } from "../src/views/ProjectCenterView"');
    const check = readFileSync(new URL("../../../../scripts/check-frontend-edition.mjs", import.meta.url), "utf8") as string;
    expect(check).toContain("const maxJavaScriptChunkBytes = 500_000");
    expect(check).toContain("Local frontend contains Connector artifacts");
    expect(check).toContain("Connector frontend is incomplete");
  });
});
