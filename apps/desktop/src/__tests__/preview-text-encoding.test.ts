import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { shouldUseReadableSourcePreview } from "../views/project-center/previewDisplay";
import type { FilePreview, PreviewTextEncoding } from "../types";

const decoder = readFileSync(new URL("../../../../crates/hangar-db/src/text_decode.rs", import.meta.url), "utf8") as string;

describe("text encoding of a preview", () => {
  /** The frontend type is a copy of the backend's names. A name that exists on
   * one side only would silently turn an edit gate or a notice off. */
  it("names exactly the encodings the backend sends", () => {
    const frontend: PreviewTextEncoding[] = ["utf-8", "utf-8-bom", "utf-16le", "utf-16be", "windows-1252", "not-utf-8"];
    // `TextEncoding::Ansi(WESTERN_EUROPEAN) => "windows-1252"`; any other code page
    // is `windows-<number>`, which the frontend type spells as a template.
    const backend = [...decoder.matchAll(/TextEncoding::\w+(?:\(\w+\))? => "([a-z0-9-]+)"/g)].map((match) => match[1]);
    expect(backend.sort()).toEqual([...frontend].sort());
    expect(decoder).toContain("TextEncoding::Ansi(code_page) => ansi_name(code_page).into()");
    expect(decoder).toContain("format!(\"windows-{code_page}\")");
    const otherCodePage: PreviewTextEncoding = "windows-1251";
    expect(otherCodePage).toBe("windows-1251");
  });
});

describe("rendered Markdown is never flattened back to plain text", () => {
  const base: Pick<FilePreview, "mode" | "fileKind" | "source" | "renderedHtml"> = {
    mode: "rendered",
    fileKind: "text",
    source: null,
    renderedHtml: "<h1>Title</h1>"
  };

  it("keeps .mdc, .mdx and .markdown rendered even when the kind says text", () => {
    for (const displayName of ["style.mdc", "README.mdx", "CHANGELOG.markdown", "notes.md"]) {
      expect(shouldUseReadableSourcePreview({ ...base, displayName })).toBe(false);
    }
    expect(shouldUseReadableSourcePreview({ ...base, displayName: "notes.txt" })).toBe(true);
  });
});
