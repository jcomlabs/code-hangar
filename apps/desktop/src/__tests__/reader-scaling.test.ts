import { describe, expect, it } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
// @ts-expect-error Node is available to Vitest, not to the desktop runtime.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { markdownHeadingAnchors } from "../views/project-center/markdownReader";
import { SOURCE_GUTTER_LINE_LIMIT, sourceLineCount, visibleSourceLineLabels } from "../views/project-center/sourceLineNumbers";
import { NumberedSourcePreview } from "../views/project-center/NumberedSourcePreview";
import { SyntaxHighlightedSource } from "../views/project-center/SyntaxHighlightedSource";

type Heading = { text: string; level: number };

/** Pre-optimization behavior, retained as a semantic oracle on bounded input. */
function originalAnchors(headings: readonly Heading[], occupied: readonly string[]) {
  const used = new Set(occupied);
  return headings.map(({ text, level }) => {
    const base = text.trim().toLocaleLowerCase()
      .replace(/[\p{P}\p{S}]/gu, (character) => character === "-" || character === "_" ? character : "")
      .replace(/\s/g, "-") || "section";
    let id = base;
    let suffix = 0;
    while (used.has(id)) id = `${base}-${++suffix}`;
    used.add(id);
    return { id, text: text.trim() || "Untitled section", level };
  });
}

const source = readFileSync(new URL("../views/project-center/markdownReader.ts", import.meta.url), "utf8") as string;
const compiled = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 }
}).outputText;

function anchorsWithLookupBudget(headings: readonly Heading[], occupied: readonly string[], budget: number) {
  let lookups = 0;
  class CountedSet<T> extends Set<T> {
    override has(value: T): boolean {
      if (++lookups > budget) throw new Error("Heading anchor lookup budget exceeded");
      return super.has(value);
    }
  }
  // Execute the actual module with a local counted Set, without patching global
  // built-ins. An operation budget catches quadratic regressions independent of
  // machine speed and fails early rather than running a long UI-blocking loop.
  const module = new Function("exports", "Set", `${compiled}\nreturn exports;`)({}, CountedSet) as {
    markdownHeadingAnchors: typeof markdownHeadingAnchors;
  };
  return { result: module.markdownHeadingAnchors(headings, occupied), lookups: () => lookups };
}

describe("large-document reader models", () => {
  it("preserves the original anchors with duplicates, literal suffixes, Unicode and occupied ids", () => {
    const labels = ["Overview", "Overview-1", "Overview", "Overview-2", "Overview-1-1",
      " Instalação! ", "项目 文档", "", "!!!", "section", "section-1", "Footnote", "FOOTNOTE", "İx"];
    const headings = Array.from({ length: 2_400 }, (_, index) => ({ text: labels[(index * 17 + Math.floor(index / 11)) % labels.length], level: index % 6 + 1 }));
    const occupied = ["overview", "overview-2", "overview-1-1", "footnote", "section", "section-4", "项目-文档"];
    expect(markdownHeadingAnchors(headings, occupied)).toEqual(originalAnchors(headings, occupied));
  });

  it("uses a linear lookup budget for thousands of repeated headings", () => {
    const count = 4_000;
    const headings = Array.from({ length: count }, () => ({ text: "Repeated heading", level: 2 }));
    const measured = anchorsWithLookupBudget(headings, [], count * 3);
    expect(measured.result).toHaveLength(count);
    expect(measured.result[0].id).toBe("repeated-heading");
    expect(measured.result.at(-1)?.id).toBe("repeated-heading-3999");
    expect(new Set(measured.result.map(({ id }) => id)).size).toBe(count);
    expect(measured.lookups()).toBeLessThanOrEqual(count * 3);
  });

  it("skips reserved suffixes once while preserving all non-heading anchors", () => {
    const count = 4_000;
    const occupied = Array.from({ length: count }, (_, index) => index ? `section-${index}` : "section");
    const originalOccupied = [...occupied];
    const measured = anchorsWithLookupBudget(Array.from({ length: count }, () => ({ text: "!!!", level: 3 })), occupied, count * 3);
    expect(measured.result[0].id).toBe("section-4000");
    expect(measured.result.at(-1)?.id).toBe("section-7999");
    expect(occupied).toEqual(originalOccupied);
  });

  it("keeps a large Source document exact while bounding offscreen gutter labels", () => {
    const sourceText = "ação\r\n".repeat(100_000) + "last line";
    const count = sourceLineCount(sourceText);
    expect(count).toBe(100_001);
    for (const contentTop of [0, -1_000_000, -2_000_000]) {
      const gutter = visibleSourceLineLabels(count, contentTop, 800, 20);
      const labels = gutter.labels.split("\n");
      expect(labels.length).toBeLessThanOrEqual(SOURCE_GUTTER_LINE_LIMIT);
      expect(gutter.first).toBeGreaterThanOrEqual(1);
      expect(gutter.last).toBeLessThanOrEqual(count);
      expect(labels[0]).toBe(String(gutter.first));
      expect(labels.at(-1)).toBe(String(gutter.last));
    }
    const props = { source: sourceText, path: "README.md" };
    const rendered = renderToStaticMarkup(createElement(NumberedSourcePreview, props));
    const originalBody = renderToStaticMarkup(createElement(SyntaxHighlightedSource, props));
    expect(rendered).toContain(originalBody);
    expect(originalBody).toContain(sourceText);
    expect(originalBody).toContain('data-highlight-limited="true"');
    expect(rendered.match(/class="source-line-labels"/g)).toHaveLength(1);
  });
});
