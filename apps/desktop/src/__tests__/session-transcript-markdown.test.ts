import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { compactSessionToolActivity, parseSessionTranscript } from "../session-transcript";
import { renderMarkdownSafe } from "../markdown";

/**
 * A session transcript is the SECOND native surface this Markdown renderer
 * serves — `SessionTurnBody` mounts its output with dangerouslySetInnerHTML,
 * exactly like the file reader does. What a real Claude or ChatGPT session
 * holds is JSONL, one assistant message per line, so a whole answer with its
 * lists and code blocks is ONE turn and reaches the renderer intact.
 *
 * This pins the path end to end: the shape a real session file has, through the
 * real parser, into the real renderer — because the browser fixture is plain
 * text and exercises none of it.
 */
const ANSWER = [
  "Here is what I changed, and why.",
  "",
  "## What changed",
  "",
  "- `markdown.ts` now keeps a nested list nested",
  "  - which is what made a sub-point read as a sibling",
  "    - and one level deeper still works",
  "- `ai_assist.rs` refuses more credential shapes",
  "",
  "## Still open",
  "",
  "- [x] the reader",
  "- [ ] the installer",
  "",
  "---",
  "",
  "> Nothing here writes to disk.",
  "> > And nothing here follows a remote link.",
  "",
  "```ts",
  "const rendered = renderMarkdownSafe(source);",
  "```",
  "",
  "Run it with --offline, and see [the guide](docs/guide.md).",
  "",
  "| step | state |",
  "| --- | --- |",
  "| read | done |"
].join("\n");

function transcript(): string {
  return [
    JSON.stringify({ role: "user", content: "What did you change?" }),
    JSON.stringify({ role: "assistant", content: ANSWER })
  ].join("\n");
}

describe("a real session transcript reaches the reader whole", () => {
  it("keeps one assistant answer as one turn, not one block per blank line", () => {
    const turns = compactSessionToolActivity(parseSessionTranscript(transcript()));
    expect(turns).toHaveLength(2);
    expect(turns[1].role).toBe("assistant");
    // The answer has ten blank lines in it. The plain-text fallback would have
    // made eleven turns of it and cut every list in half.
    expect(turns[1].content).toBe(ANSWER);
  });

  it("renders every construct of that answer, inert", () => {
    const turns = compactSessionToolActivity(parseSessionTranscript(transcript()));
    const { html } = renderMarkdownSafe(turns[1].content, { localLinks: "inert" });

    expect(html, "three-level nesting").toMatch(/<ul>.*<ul>.*<ul>/s);
    expect(html, "a done task").toContain('<input type="checkbox" disabled checked />');
    expect(html, "an open task").toContain('<input type="checkbox" disabled />');
    expect(html, "a rule").toContain("<hr />");
    expect(html, "a quote inside a quote").toMatch(/<blockquote>(?:(?!<\/blockquote>).)*<blockquote>/s);
    expect(html, "a fenced block").toContain('<pre><code class="language-ts">');
    expect(html, "a table").toContain("<td>done</td>");
    expect(html, "inline code").toContain("<code>markdown.ts</code>");
    // A flag written in prose survives being read.
    expect(html, "a command-line flag").toContain("--offline");

    // Nothing in a transcript is clickable, and no source marker leaks.
    expect(html).not.toContain("<a ");
    expect(html).toContain('<span class="preview-local-link-inert">the guide</span>');
    for (const marker of ["- [ ]", "- [x]", "```", "| step |"]) {
      expect(html, `leaked marker ${marker}`).not.toContain(marker);
    }
  });

  it("is mounted by the surface this test is about", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    const sessionView = readFileSync(new URL("../views/SessionCenterView.tsx", import.meta.url), "utf8") as string;
    const body = readFileSync(new URL("../views/SessionTurnBody.tsx", import.meta.url), "utf8") as string;
    expect(body).toContain('renderMarkdownSafe(content, { localLinks: "inert" }).html');
    // The app opens the conversation reader, which renders each turn with it.
    expect(app).toContain('import("./views/SessionCenterView")');
    expect(sessionView).toContain('import("./SessionTurnBody")');
    expect(sessionView).toContain("<SessionTurnBody content={turn.content} />");
  });
});
