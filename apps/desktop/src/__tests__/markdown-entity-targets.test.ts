import { describe, expect, it } from "vitest";
import { renderMarkdownSafe } from "../markdown";

/**
 * Entity references are resolved in TEXT now, so the obvious next question is
 * whether the same trick reaches a link TARGET — `&#106;avascript:` decoding
 * into `javascript:` after `isRemoteTarget` has already judged it.
 *
 * It must not. A target is judged as the author wrote it and is never decoded,
 * so an encoded scheme stays an unrecognised string rather than becoming a
 * scheme the guard already waved through. These cases pin that boundary from
 * both ends: text decodes, targets do not.
 */
const TARGETS = [
  ["decimal entity scheme", "&#106;avascript:alert(1)"],
  ["hex entity scheme", "&#x6a;avascript:alert(1)"],
  ["entity colon", "javascript&colon;alert(1)"],
  ["entity inside vbscript", "vb&#115;cript:msgbox(1)"],
  ["plain script scheme", "javascript:alert(1)"],
  ["uppercase scheme", "JavaScript:alert(1)"],
  ["whitespace padded", " javascript:alert(1)"],
] as const;

describe("an entity cannot smuggle a scheme into a link target", () => {
  it.each(TARGETS)("keeps %s out of anything a click can follow", (_label, target) => {
    const { html } = renderMarkdownSafe(`[click me](${target})`);

    // The label still reaches the reader — refusing the target must not swallow
    // the sentence it was written in.
    expect(html).toContain("click me");

    // Never a live href, and never the decoded scheme anywhere in the output.
    expect(html).not.toMatch(/href="(?!#")/);
    expect(html.toLowerCase()).not.toContain("javascript:alert");
    expect(html.toLowerCase()).not.toContain("vbscript:msgbox");
  });

  it("still resolves the same entity when it is ordinary text", () => {
    const { html } = renderMarkdownSafe("A &#169; and a &copy; are the same thing.");
    expect(html).toContain("A © and a © are the same thing.");
  });

  it("leaves a name it does not know exactly as the author typed it", () => {
    const { html } = renderMarkdownSafe("Not an entity: &notarealentity; stays put.");
    expect(html).toContain("&amp;notarealentity;");
  });

  it("does not decode inside code, where CommonMark says it must not", () => {
    const { html } = renderMarkdownSafe("Inline `&copy;` and a fence:\n\n```\n&copy;\n```");
    expect(html).toContain("<code>&amp;copy;</code>");
    expect(html).toContain("<pre><code>&amp;copy;\n</code></pre>");
  });
});

describe("words that look like a named character", () => {
  it("shows them as they are written, without failing", () => {
    for (const name of ["constructor", "toString", "valueOf", "hasOwnProperty"]) {
      expect(renderMarkdownSafe(`before &${name}; after`).html).toContain(`before &amp;${name}; after`);
    }
    expect(renderMarkdownSafe("&copy;").html).toContain("©");
  });
});
