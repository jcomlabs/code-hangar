import { describe, expect, it } from "vitest";
import { renderMarkdownSafe } from "../markdown";
import { MARKDOWN_FIDELITY_CORPUS } from "./fixtures/markdown-fidelity-corpus";

describe("Markdown browser characterization — not native parity proof", () => {
  it.each(MARKDOWN_FIDELITY_CORPUS)("records the browser's actual $id output", (sample) => {
    const rendered = renderMarkdownSafe(sample.source);
    for (const text of sample.browser.includes) expect(rendered.html).toContain(text);
    for (const text of sample.browser.excludes ?? []) expect(rendered.html).not.toContain(text);
    if (sample.browser.headings) expect(rendered.headings).toEqual(sample.browser.headings);
    if (sample.browser.links) expect(rendered.links).toEqual(sample.browser.links);
    // These tests intentionally expose current browser limitations. Native
    // statements are separate, unexecuted source expectations, not golden HTML.
    expect(sample.nativeSourceExpectation.length).toBeGreaterThan(0);
  });

  it("does not invent file-preview readiness, completeness or IO evidence", () => {
    const sample = MARKDOWN_FIDELITY_CORPUS.find((entry) => entry.id === "truncated-mid-code-input");
    expect(sample).toBeDefined();
    const rendered = renderMarkdownSafe(sample!.source);
    expect(Object.keys(rendered).sort()).toEqual(["headings", "html", "links"]);
    expect(rendered).not.toHaveProperty("truncated");
    expect(rendered).not.toHaveProperty("previewLimitBytes");
    expect(rendered).not.toHaveProperty("state");
    expect(rendered).not.toHaveProperty("systemErrorCode");
  });
});
