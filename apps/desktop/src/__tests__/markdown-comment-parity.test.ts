import { describe, expect, it } from "vitest";
import { renderMarkdownSafe } from "../markdown";

/** Parity with the native renderer (crates/hangar-preview/src/lib.rs): every
 * input here is also pinned there, with the same expectations. Markdown is
 * rendered twice in this app — natively for project files and here for AI
 * answers and transcripts — and the two must hide and show the same things.
 * That includes a comment that runs past a blank line or never closes: both
 * hide everything up to its `-->`, or to the end of the text. A line that starts
 * with `<!--` and goes on after the comment is not here: CommonMark makes it an
 * HTML block, which the native renderer shows as plain text, so the two differ
 * there (see stripHtmlComments in markdown.ts). */
describe("HTML comments are hidden, never code that looks like one", () => {
  it("keeps a comment marker written in a code span, and everything after it", () => {
    const rendered = renderMarkdownSafe(
      "Wrap private notes in `<!--` so the model skips them.\n\n## Build\n\nRun cargo build.\n\n## Test\n\nRun cargo test.\n"
    );
    expect(rendered.html).toContain("<code>&lt;!--</code>");
    expect(rendered.headings).toEqual(["Build", "Test"]);
    expect(rendered.html).toContain("Run cargo test.");

    expect(renderMarkdownSafe("Use `<!-- x -->` to hide a note.").html).toContain("<code>&lt;!-- x --&gt;</code>");
  });

  it("keeps a comment marker in indented code", () => {
    const rendered = renderMarkdownSafe("Intro.\n\n    <!-- indented code\n\n## After\n\nText.");
    expect(rendered.html).toContain("&lt;!-- indented code");
    expect(rendered.headings).toEqual(["After"]);
  });

  it("keeps a comment marker in a fence inside a quote", () => {
    const rendered = renderMarkdownSafe("> ```html\n> <!-- open\n> ```\n\n## After\n\nText.");
    expect(rendered.html).toContain("&lt;!-- open");
    expect(rendered.headings).toEqual(["After"]);
  });

  it("keeps a mermaid arrow in its fence after an inline-code marker", () => {
    const rendered = renderMarkdownSafe(
      "Mark notes with `<!--`.\n\n```mermaid\nA --> B\n```\n\n## After\n\n<!-- hidden -->\nVisible"
    );
    expect(rendered.html).toContain("A --&gt; B");
    expect(rendered.headings).toEqual(["After"]);
    expect(rendered.html).not.toContain("hidden");
    expect(rendered.html).toContain("Visible");
  });

  it("still hides real comments wherever they are", () => {
    const paragraph = renderMarkdownSafe("Keep <!-- a\nsecret --> this.");
    expect(paragraph.html).not.toContain("secret");
    expect(paragraph.html).toContain("Keep");
    expect(paragraph.html).toContain("this.");

    const heading = renderMarkdownSafe("# Title <!-- draft -->");
    expect(heading.headings).toEqual(["Title"]);
    expect(heading.html).not.toContain("draft");

    const nested = renderMarkdownSafe("- item <!-- private -->\n\n> quote <!-- private2 -->");
    expect(nested.html).not.toContain("private");
    expect(nested.html).toContain("item");
    expect(nested.html).toContain("quote");

    // Inside a list item an indented comment is list content, not code.
    const listItem = renderMarkdownSafe("- item\n\n    <!-- list note -->\n\nAfter");
    expect(listItem.html).not.toContain("list note");
    expect(listItem.html).toContain("After");

    // An indented line inside a paragraph is prose, not code.
    const afterText = renderMarkdownSafe("Some prose\n    <!-- wrapped note -->\nmore prose");
    expect(afterText.html).not.toContain("wrapped note");
  });

  // CommonMark ends a paragraph, a list item or an HTML block at a blank line,
  // so the native parser never sees these as one comment; its renderer carries
  // the open comment across blocks instead. Pinned there in
  // a_comment_that_runs_past_a_blank_line_stays_hidden.
  it("hides a comment that runs past a blank line, and any link in it", () => {
    const paragraph = renderMarkdownSafe("Notes <!-- draft\n\nprivate [x](../secret.md) -->\ntail");
    expect(paragraph.html).toContain("Notes");
    expect(paragraph.html).not.toContain("draft");
    expect(paragraph.html).not.toContain("private");
    expect(paragraph.html).toContain("tail");
    expect(paragraph.links).toEqual([]);

    const status = renderMarkdownSafe("Status: done <!-- internal note\n\nsecret plan [x](private.md) -->\n\nAfter");
    expect(status.html).toContain("Status: done");
    expect(status.html).not.toContain("secret");
    expect(status.links).toEqual([]);
    expect(status.html).toContain("After");

    const details = renderMarkdownSafe("<details>\n<!-- hidden a\n\nhidden b -->\n</details>\n\nAfter");
    expect(details.html).not.toContain("hidden");
    expect(details.html).toContain("After");

    const div = renderMarkdownSafe("<div>\n<!-- a\n\nsecret -->\n</div>\n\nAfter");
    expect(div.html).not.toContain("secret");
    expect(div.html).toContain("After");

    const item = renderMarkdownSafe("- item <!-- a\n\n  still hidden -->\n\nAfter");
    expect(item.html).toContain("item");
    expect(item.html).not.toContain("still hidden");
    expect(item.html).toContain("After");
  });

  it("hides the rest of the text after an inline comment that never closes", () => {
    const rendered = renderMarkdownSafe("Visible <!-- never closed\n\n# Hidden\n\n[x](a.md)");
    expect(rendered.html).toContain("Visible");
    expect(rendered.html).not.toContain("never");
    expect(rendered.html).not.toContain("Hidden");
    expect(rendered.headings).toEqual([]);
    expect(rendered.links).toEqual([]);
  });

  it("opens no comment at a marker written as an entity", () => {
    const rendered = renderMarkdownSafe("Say &lt;!-- this\n\nAfter");
    expect(rendered.html).toContain("this");
    expect(rendered.html).toContain("After");
  });

  it("does not let an unmatched backtick shield a real comment", () => {
    const rendered = renderMarkdownSafe("A lone ` tick <!-- hidden --> then text");
    expect(rendered.html).not.toContain("hidden");
    expect(rendered.html).toContain("then text");
  });
});

describe("a byte order mark is not content", () => {
  it("does not hide the first heading", () => {
    const rendered = renderMarkdownSafe("﻿# Title\r\n\r\nBody.");
    expect(rendered.html).toContain("<h1>Title</h1>");
    expect(rendered.headings).toEqual(["Title"]);
    expect(rendered.html).not.toContain("﻿");
  });

  it("does not break front matter", () => {
    const rendered = renderMarkdownSafe("﻿---\r\nname: helper\r\ndescription: Does things\r\n---\r\n\r\n# Skill\r\n");
    expect(rendered.html).toContain("markdown-frontmatter");
    expect(rendered.html).toContain("<dt>name</dt><dd>helper</dd>");
    expect(rendered.headings).toEqual(["Skill"]);
  });
});
