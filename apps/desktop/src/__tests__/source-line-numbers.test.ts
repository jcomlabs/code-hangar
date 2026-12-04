import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { NumberedSourcePreview } from "../views/project-center/NumberedSourcePreview";
import { SyntaxHighlightedSource } from "../views/project-center/SyntaxHighlightedSource";
import { sourceLineCount, visibleSourceLineLabels, SOURCE_GUTTER_LINE_LIMIT } from "../views/project-center/sourceLineNumbers";

describe("bounded Source line numbers", () => {
  it("masks the reader's left padding during horizontal scrolling with an opaque, theme-matched decoration", () => {
    const css = readFileSync(new URL("../views/project-center/markdown-reader.css", import.meta.url), "utf8") as string;
    const gutter = css.slice(css.indexOf(".source-line-gutter {")).split("}")[0];
    const mask = css.slice(css.indexOf(".source-line-gutter::before {")).split("}")[0];
    expect(gutter).toContain("background: var(--surface)");
    expect(mask).toContain('content: ""');
    expect(mask).toContain("right: calc(100% + 1px)");
    expect(mask).toContain("width: 100vw");
    expect(mask).toContain("background: var(--reader-padding-background)");
    expect(mask).toContain("pointer-events: none");
    expect(css).toMatch(/\.preview-surface\s*\{\s*--reader-padding-background: #fff;/);
    expect(css).toMatch(/\.app-shell\[data-theme="oled"\] \.preview-surface\s*\{\s*--reader-padding-background: #000;/);
  });
  it("inherits the app's text-size preference and measures the source font for exact gutter alignment", () => {
    const css = readFileSync(new URL("../views/project-center/markdown-reader.css", import.meta.url), "utf8") as string;
    const component = readFileSync(new URL("../views/project-center/NumberedSourcePreview.tsx", import.meta.url), "utf8") as string;
    for (const selector of [".numbered-source-preview", ".source-line-gutter"]) {
      const rule = css.slice(css.indexOf(`${selector} {`)).split("}")[0];
      expect(rule).toContain("font: inherit");
      expect(rule).not.toContain("13px");
    }
    expect(css).toMatch(/\.preview-surface \.source-preview\s*\{\s*font-size: inherit;/);
    expect(component).toContain("getComputedStyle(sourceElement)");
    expect(component).toContain("observer?.observe(sourceElement)");
    const larger = visibleSourceLineLabels(1000, -2325, 500, 23.25);
    expect(larger.first).toBe(98);
    expect(larger.offset).toBe(2255.25);
  });
  it("counts LF, Windows CRLF, legacy CR, mixed endings and a final empty line without rewriting source", () => {
    for (const [source, count] of [["", 1], ["one", 1], ["one\n", 2], ["one\r\n", 2], ["one\rtwo", 2], ["a\r\nb\nc\rd\n", 5], ["\n\n", 3], ["Olá 🌍\r\nfim", 2]] as const) {
      expect(sourceLineCount(source)).toBe(count);
    }
  });

  it("shows the visible line window with overscan, including the start and end of a document", () => {
    expect(visibleSourceLineLabels(3, 0, 500, 20)).toEqual({ first: 1, last: 3, offset: 0, labels: "1\n2\n3" });
    const middle = visibleSourceLineLabels(1000, -2000, 500, 20);
    expect(middle.first).toBe(98);
    expect(middle.last).toBe(128);
    expect(middle.offset).toBe(1940);
    expect(middle.labels.split("\n")[3]).toBe("101");
    expect(visibleSourceLineLabels(1000, -20_000, 500, 20).last).toBe(1000);
  });

  it("never creates a huge label string even for a million-line authorized preview", () => {
    const large = visibleSourceLineLabels(1_000_000, -10_000_000, 1_000_000, 20);
    expect(large.labels.split("\n")).toHaveLength(SOURCE_GUTTER_LINE_LIMIT);
    expect(large.labels.length).toBeLessThan(3000);
    expect(large.first).toBe(499998);
    expect(visibleSourceLineLabels(10, 0, 100, NaN).last).toBe(8);
  });

  it("retains the exact syntax/source DOM and puts labels only in a hidden decoration attribute", () => {
    const props = { source: 'const a = "<img onerror=alert(1)>";\r\n// second\n\nend', path: "demo.ts" };
    const original = renderToStaticMarkup(createElement(SyntaxHighlightedSource, props));
    const numbered = renderToStaticMarkup(createElement(NumberedSourcePreview, props));
    expect(numbered).toContain(original);
    expect(numbered).toContain('class="source-line-gutter" aria-hidden="true"');
    expect(numbered).toMatch(/class="source-line-labels"[^>]*data-line-labels="1\n2\n3\n4"[^>]*><\/span>/);
    expect(numbered).not.toContain("<img onerror");
    expect(numbered).toContain("Source · 4 lines");
  });
});
