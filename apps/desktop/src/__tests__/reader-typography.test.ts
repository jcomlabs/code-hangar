// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css: string = readFileSync(new URL("../views/project-center/markdown-reader.css", import.meta.url), "utf8");

describe("document typography independent of dense application chrome", () => {
  it("never shrinks rendered text when the user increases the reading size", () => {
    const values = [
      /data-font-size="compact"\]\s*\{ --document-reading-size: (\d+)px;/,
      /\.app-shell\s*\{ --document-reading-size: (\d+)px;/,
      /data-font-size="large"\]\s*\{ --document-reading-size: (\d+)px;/,
      /data-font-size="xlarge"\]\s*\{ --document-reading-size: (\d+)px;/
    ].map(pattern => Number(css.match(pattern)?.[1]));
    expect(values).toEqual([14, 15, 17, 19]);
    expect(values.every((value, index) => index === 0 || value > values[index - 1]!)).toBe(true);
  });
  it("scales tables, block code and headings with the reading text", () => {
    expect(css).toMatch(/\.app-shell \.preview-surface > \.markdown-preview\s*\{\s*font-size: var\(--document-reading-size\)/);
    expect(css).toMatch(/\.preview-surface > \.markdown-preview table\s*\{ font-size: inherit;/);
    expect(css).toMatch(/\.preview-surface > \.markdown-preview pre\s*\{ font-size: 0\.92em;/);
    expect(css).toMatch(/\.preview-surface > \.markdown-preview pre code\s*\{\s*font-size: inherit;/);
    for (const level of [1, 2, 3]) expect(css).toMatch(new RegExp(`\\.preview-surface > \\.markdown-preview h${level}\\s*\\{ font-size: [\\d.]+em;`));
  });
});
