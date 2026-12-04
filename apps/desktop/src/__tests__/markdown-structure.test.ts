import { describe, expect, it } from "vitest";
import { markdownToPlainText, renderMarkdownSafe } from "../markdown";

/**
 * The block constructs an AI answer or a session transcript really contains.
 *
 * `markdown.ts` is not only the browser fixture renderer: it is the parser
 * behind `AiMarkdown` (assist answers) and `SessionTurnBody` (session
 * transcripts), both of which mount its output with dangerouslySetInnerHTML.
 * Every case below was FAILING when this file was written, and each failure was
 * visible to a reader: nesting flattened, escapes inverted, hidden comments on
 * show. They are exact assertions on purpose — "contains a <ul>" passed while
 * the nesting was gone.
 */
describe("Markdown block structure", () => {
  const html = (source: string) => renderMarkdownSafe(source).html;

  it("keeps a nested list nested, instead of promoting the child to a sibling", () => {
    expect(html("- outer\n  - inner")).toBe("<ul><li>outer<ul><li>inner</li></ul></li></ul>");
    expect(html("- a\n  - b\n    - c")).toBe("<ul><li>a<ul><li>b<ul><li>c</li></ul></li></ul></li></ul>");
    expect(html("- parent\n  - child\n- sibling")).toBe(
      "<ul><li>parent<ul><li>child</li></ul></li><li>sibling</li></ul>"
    );
  });

  it("does not renumber a list just because the author left blank lines between items", () => {
    expect(html("1. first\n\n2. second\n\n3. third")).toBe(
      "<ol><li>first</li><li>second</li><li>third</li></ol>"
    );
    expect(html("7. Seven\n8. Eight")).toBe('<ol start="7"><li>Seven</li><li>Eight</li></ol>');
  });

  it("still ends a list at a change of kind and at a following paragraph", () => {
    expect(html("- a\n1. b")).toBe("<ul><li>a</li></ul><ol><li>b</li></ol>");
    expect(html("- a\n\nAfter.")).toBe("<ul><li>a</li></ul><p>After.</p>");
  });

  it("keeps a wrapped bullet inside its bullet", () => {
    expect(html("- first line\n  second line")).toBe("<ul><li>first line second line</li></ul>");
  });

  it("renders a task list as boxes the reader can see and cannot change", () => {
    expect(html("- [x] Reviewed\n- [ ] Pending")).toBe(
      '<ul><li class="task-list-item"><input type="checkbox" disabled checked />Reviewed</li>' +
        '<li class="task-list-item"><input type="checkbox" disabled />Pending</li></ul>'
    );
    // GFM needs the space; without it this is ordinary text, not a checkbox.
    expect(html("- [x]squashed")).toBe("<ul><li>[x]squashed</li></ul>");
  });

  it("breaks the line where the author asked for a break", () => {
    expect(html("line one  \nline two")).toBe("<p>line one<br />line two</p>");
    expect(html("line one\\\nline two")).toBe("<p>line one<br />line two</p>");
    // A single trailing space is not a break, and neither is a soft wrap.
    expect(html("line one \nline two")).toBe("<p>line one line two</p>");
    expect(html("- one  \n  two")).toBe("<ul><li>one<br />two</li></ul>");
  });

  it("joins a wrapped paragraph before parsing it, so a run may cross the wrap", () => {
    expect(html("Read *the whole\nfile* now.")).toBe("<p>Read <em>the whole file</em> now.</p>");
  });

  it("renders a thematic break in all three spellings, spaced or not", () => {
    for (const rule of ["---", "***", "___", "- - -", "* * *"]) {
      expect(html(`before\n\n${rule}\n\nafter`)).toBe("<p>before</p><hr /><p>after</p>");
    }
  });

  it("reads a setext underline as the title of the paragraph above it", () => {
    expect(html("Title\n=====")).toBe("<h1>Title</h1>");
    // `---` under a paragraph is a heading, not a rule. Under nothing it is a rule.
    expect(html("Title\n---")).toBe("<h2>Title</h2>");
    expect(html("---")).toBe("<hr />");
    expect(renderMarkdownSafe("Title\n=====").headings).toEqual(["Title"]);
  });

  it("renders an indented block as code, and never at the cost of a paragraph", () => {
    expect(html("    const a = 1;")).toBe("<pre><code>const a = 1;\n</code></pre>");
    expect(html("    first\n\n    second")).toBe("<pre><code>first\n\nsecond\n</code></pre>");
    // An indented code block may not interrupt a paragraph: this is wrapped prose.
    expect(html("text\n    more text")).toBe("<p>text more text</p>");
    // Nor a list: this is an indented continuation of the item.
    expect(html("- item\n    more")).toBe("<ul><li>item more</li></ul>");
  });

  it("drops the closing hashes of a heading, which are syntax and not the title", () => {
    expect(html("## Heading ##")).toBe("<h2>Heading</h2>");
    expect(renderMarkdownSafe("## Heading ##").headings).toEqual(["Heading"]);
    // A hash that belongs to the text stays.
    expect(html("## Issue #42")).toBe("<h2>Issue #42</h2>");
  });

  it("nests a blockquote inside a blockquote instead of printing two in a row", () => {
    expect(html("> outer\n> > inner")).toBe(
      "<blockquote><p>outer</p><blockquote><p>inner</p></blockquote></blockquote>"
    );
    expect(html("> First line\n> Second line")).toBe("<blockquote><p>First line Second line</p></blockquote>");
    expect(html("> - one\n> - two")).toBe("<blockquote><ul><li>one</li><li>two</li></ul></blockquote>");
    expect(html("> # Quoted title")).toBe("<blockquote><h1>Quoted title</h1></blockquote>");
  });

  it("gives a bare URL in angle brackets the same treatment as any other link", () => {
    expect(html("See <https://example.invalid/x> here.")).toBe(
      '<p>See <span class="preview-remote-link" data-help="Web links are turned off here. Code Hangar ' +
        'never opens a web address from a preview.">https://example.invalid/x</span> here.</p>'
    );
    expect(renderMarkdownSafe("<https://example.invalid/x>").links).toEqual([
      { label: "https://example.invalid/x", target: "https://example.invalid/x", isRemote: true }
    ]);
    expect(renderMarkdownSafe("<reader@example.invalid>").links).toEqual([
      { label: "reader@example.invalid", target: "mailto:reader@example.invalid", isRemote: false }
    ]);
    // In a transcript nothing is clickable, autolinks included.
    expect(renderMarkdownSafe("<https://example.invalid/x>", { localLinks: "inert" }).html).not.toContain("<a ");
  });

  it("leaves text that merely looks like an autolink as text", () => {
    expect(html("<not a link>")).toBe("<p>&lt;not a link&gt;</p>");
    expect(html("<span id=\"custom\">")).toBe("<p>&lt;span id=&quot;custom&quot;&gt;</p>");
  });

  it("names a heading by what the reader sees, not by its source", () => {
    expect(renderMarkdownSafe("# Install **now** with `npm`").headings).toEqual(["Install now with npm"]);
    expect(renderMarkdownSafe("Install **now**\n===").headings).toEqual(["Install now"]);
  });
});

// A link destination may contain balanced parentheses and may be followed by a
// title. Reading it as "everything up to the first `)`" pointed the link
// somewhere the author never wrote AND spilled the rest into the text.
describe("Markdown link destinations", () => {
  const html = (source: string) => renderMarkdownSafe(source).html;

  it("keeps balanced parentheses inside the destination", () => {
    expect(html("[guide](docs/a(b).md#part)")).toBe(
      '<p><a href="#" data-local-path="docs/a(b).md#part">guide</a></p>'
    );
    expect(renderMarkdownSafe("[g](docs/a(b).md)").links).toEqual([
      { label: "g", target: "docs/a(b).md", isRemote: false }
    ]);
  });

  it("points at the file and not at the file plus its title", () => {
    expect(html('[guide](docs/guide.md "The guide")')).toBe(
      '<p><a href="#" data-local-path="docs/guide.md">guide</a></p>'
    );
    expect(html("[guide](<docs/my guide.md>)")).toBe(
      '<p><a href="#" data-local-path="docs/my guide.md">guide</a></p>'
    );
  });

  it("leaves an unbalanced destination as text rather than guessing one", () => {
    expect(html("[guide](docs/a(b.md")).toBe("<p>[guide](docs/a(b.md</p>");
  });
});

// Reference links used to be shown to the reader as their own source text, and
// the link never reached the document's relationship metadata.
describe("Markdown reference links", () => {
  const html = (source: string) => renderMarkdownSafe(source).html;

  it("resolves the full, collapsed and shortcut forms", () => {
    expect(html("Read [the guide][guide].\n\n[guide]: docs/guide.md")).toBe(
      '<p>Read <a href="#" data-local-path="docs/guide.md">the guide</a>.</p>'
    );
    expect(html("Read [guide][].\n\n[guide]: docs/guide.md")).toBe(
      '<p>Read <a href="#" data-local-path="docs/guide.md">guide</a>.</p>'
    );
    expect(html("Read [guide].\n\n[guide]: docs/guide.md")).toBe(
      '<p>Read <a href="#" data-local-path="docs/guide.md">guide</a>.</p>'
    );
  });

  it("resolves a reference used before its definition, and matches case-insensitively", () => {
    expect(html("[The Guide][GUIDE]\n\n[guide]: docs/guide.md")).toContain('data-local-path="docs/guide.md"');
  });

  it("collects the link, and applies the same remote policy", () => {
    expect(renderMarkdownSafe("[g][x]\n\n[x]: docs/g.md").links).toEqual([
      { label: "g", target: "docs/g.md", isRemote: false }
    ]);
    const remote = renderMarkdownSafe("[site][x]\n\n[x]: https://example.invalid");
    expect(remote.html).toContain("preview-remote-link");
    expect(remote.html).not.toContain('href="https://example.invalid"');
    expect(html("![logo][x]\n\n[x]: https://example.invalid/a.png")).toContain("Remote image blocked");
  });

  it("leaves a reference with no definition exactly as written", () => {
    expect(html("Read [the guide][missing].")).toBe("<p>Read [the guide][missing].</p>");
    expect(html("Text[^note].\n\n[^note]: Detail.")).toBe("<p>Text[^note].</p><p>[^note]: Detail.</p>");
  });

  it("does not take a definition out of a code block", () => {
    expect(html("```\n[guide]: docs/guide.md\n```")).toBe(
      "<pre><code>[guide]: docs/guide.md\n</code></pre>"
    );
    expect(renderMarkdownSafe("```\n[x]: docs/a.md\n```\n\n[x]").links).toEqual([]);
  });

  it("cannot smuggle markup through a definition", () => {
    const rendered = renderMarkdownSafe('[g][x]\n\n[x]: a"onmouseover="alert(1)').html;
    expect(rendered).not.toContain('onmouseover="alert(1)');
    expect(rendered).toContain('data-local-path="a&quot;onmouseover=&quot;alert(1)"');
  });
});

// One Markdown file in eight under a real AI project folder opens with a YAML
// header - skills, agents and commands all do. Parsed as Markdown it produced a
// stray rule followed by a heading made of the file's own keys. Both renderers
// now show it as what it is; the native tests in crates/hangar-preview pin the
// same output shape.
describe("Markdown front matter", () => {
  const html = (source: string) => renderMarkdownSafe(source).html;

  it("shows a simple header as the metadata it is", () => {
    expect(html('---\nname: code-review\ndescription: "Reviews a change"\n---\n\n# Title')).toBe(
      '<div class="markdown-frontmatter"><p class="markdown-frontmatter-label">Front matter</p>' +
        "<dl><dt>name</dt><dd>code-review</dd><dt>description</dt><dd>Reviews a change</dd></dl></div>" +
        "<h1>Title</h1>"
    );
    expect(renderMarkdownSafe("---\nname: x\n---\n\n# Title").headings).toEqual(["Title"]);
  });

  it("shows nested or list-shaped YAML as written instead of flattening it", () => {
    const rendered = html("---\ntools:\n  - read\n  - write\n---\n\nBody.");
    expect(rendered).toContain("<pre><code>tools:\n  - read\n  - write\n</code></pre>");
    expect(rendered).not.toContain("<dl>");
    expect(rendered).toContain("<p>Body.</p>");
  });

  it("closes on `...` as well, and accepts an empty header", () => {
    expect(html("---\nname: x\n...\n\nBody.")).toContain("<dd>x</dd>");
    expect(html("---\n---\n\nBody.")).toContain("<pre><code></code></pre>");
  });

  it("does not turn a rule into a header, or swallow a document", () => {
    // An unterminated delimiter is a document that starts with a rule.
    expect(html("---\n\n# Still a document")).toBe("<hr /><h1>Still a document</h1>");
    expect(html("Intro\n\n---\n\nBody.")).toBe("<p>Intro</p><hr /><p>Body.</p>");
    // A quote is not the start of a document.
    expect(html("> ---\n> name: x\n> ---")).not.toContain("markdown-frontmatter");
  });

  it("cannot smuggle markup through a key or a value", () => {
    const rendered = html('---\nname: <script>alert(1)</script>\n---');
    expect(rendered).not.toContain("<script>");
    expect(rendered).toContain("&lt;script&gt;");
    expect(html('---\nname: a" onmouseover="alert(1)\n---')).not.toContain('onmouseover="alert(1)');
  });

  it("is read as words by search, not as one run-on string", () => {
    expect(markdownToPlainText("---\nname: code-review\n---\n\nBody.")).toBe(
      "Front matter name code-review Body."
    );
  });
});

// A backslash escape has to be resolved before anything else can claim the
// character it protects. The bug this pins was self-inflicted: adding
// single-marker emphasis made `\*not italic\*` render AS emphasis, with the
// backslashes still visible - the reader saw the opposite of the text.
describe("Markdown backslash escapes", () => {
  const html = (source: string) => renderMarkdownSafe(source).html;

  it("shows the character and not the backslash", () => {
    expect(html("literal \\*not italic\\*")).toBe("<p>literal *not italic*</p>");
    expect(html("\\_not\\_ emphasis")).toBe("<p>_not_ emphasis</p>");
    expect(html("\\# not a heading")).toBe("<p># not a heading</p>");
    expect(html("\\[not a link\\](x)")).toBe("<p>[not a link](x)</p>");
  });

  it("does not let an escaped marker close an emphasised run", () => {
    expect(html("*a \\* b*")).toBe("<p><em>a * b</em></p>");
  });

  it("leaves a backslash alone when it is not an escape", () => {
    expect(html("C:\\Users\\name")).toBe("<p>C:\\Users\\name</p>");
    expect(html("a \\q b")).toBe("<p>a \\q b</p>");
  });

  it("does not apply escapes inside code, where a backslash is a character", () => {
    expect(html("`a \\* b`")).toBe("<p><code>a \\* b</code></p>");
    expect(html("```\na \\* b\n```")).toBe("<pre><code>a \\* b\n</code></pre>");
  });
});

// The native renderer strips HTML comments before parsing. The browser renderer
// did not, so a note the author had hidden was displayed verbatim AND its links
// were collected into the document's relationship metadata.
describe("Markdown HTML comments", () => {
  const html = (source: string) => renderMarkdownSafe(source).html;

  it("hides a comment and everything the author put inside it", () => {
    expect(html("before <!-- hidden --> after")).toBe("<p>before  after</p>");
    expect(renderMarkdownSafe("a <!-- [x](docs/secret.md) --> b").links).toEqual([]);
  });

  it("hides a comment that spans several lines", () => {
    const rendered = renderMarkdownSafe("Visible\n\n<!-- hidden\nstill hidden\n-->\n\nAlso visible");
    expect(rendered.html).not.toContain("hidden");
    expect(rendered.html).toContain("Visible");
    expect(rendered.html).toContain("Also visible");
  });

  it("hides an unterminated comment rather than showing what follows it", () => {
    expect(html("before <!-- never closed\nsecret")).toBe("<p>before</p>");
  });

  it("keeps comment syntax visible inside code, where it is an example", () => {
    expect(html("```html\n<!-- example -->\n```")).toBe(
      '<pre><code class="language-html">&lt;!-- example --&gt;\n</code></pre>'
    );
  });
});

// SECURITY_INVARIANTS.md requires the preview to sanitise HTML, execute no
// scripts and fetch no remote images. Both native surfaces mount this output
// with dangerouslySetInnerHTML, so every construct added above is pinned here.
describe("the new block constructs cannot become an injection vector", () => {
  it("escapes markup carried by an escape, a task label, a heading or a quote", () => {
    for (const source of [
      "\\<script\\>alert(1)\\</script\\>",
      "- [x] <script>alert(1)</script>",
      "<script>alert(1)</script>\n=====",
      "> <script>alert(1)</script>",
      "    <script>alert(1)</script>"
    ]) {
      const rendered = renderMarkdownSafe(source).html;
      expect(rendered).not.toContain("<script>");
      expect(rendered).toContain("&lt;script");
    }
  });

  it("does not let an autolink smuggle an attribute into a real tag", () => {
    const remote = renderMarkdownSafe('<https://example.invalid/a"onmouseover="alert(1)>').html;
    expect(remote).not.toContain('onmouseover="alert(1)');
    expect(remote).toContain("&quot;onmouseover=&quot;");

    const local = renderMarkdownSafe('<mailto:a"onmouseover="alert(1)@example.invalid>').html;
    expect(local).not.toContain('onmouseover="alert(1)');
    expect(local).toContain('data-local-path="mailto:a&quot;onmouseover=&quot;alert(1)@example.invalid"');
  });

  it("never emits an editable checkbox, a name or a value from the document", () => {
    const rendered = renderMarkdownSafe('- [x] a" name="x" value="y').html;
    expect(rendered).toContain('<input type="checkbox" disabled checked />');
    expect(rendered).not.toContain('name="x"');
    expect(rendered).not.toContain('value="y"');
  });

  it("still blocks a remote image wherever the new constructs can carry one", () => {
    for (const source of [
      "- [ ] ![x](https://example.invalid/a.png)",
      "> ![x](https://example.invalid/a.png)",
      "- a\n  - ![x](https://example.invalid/a.png)"
    ]) {
      const rendered = renderMarkdownSafe(source).html;
      expect(rendered).toContain("Remote image blocked");
      expect(rendered).not.toContain("example.invalid");
      expect(rendered).not.toContain("<img");
    }
  });
});

// This renderer is synchronous and blocks painting. A transcript someone pasted
// must not be able to freeze the window, so every nested structure is bounded.
describe("Markdown structure stays bounded", () => {
  it("bounds blockquote nesting instead of recursing per marker", () => {
    const rendered = renderMarkdownSafe(`${"> ".repeat(400)}deep`).html;
    expect((rendered.match(/<blockquote>/g) ?? []).length).toBeLessThanOrEqual(8);
    expect(rendered).toContain("deep");
  });

  it("bounds list nesting instead of opening a list per indentation step", () => {
    const source = Array.from({ length: 60 }, (_, depth) => `${"  ".repeat(depth)}- item ${depth}`).join("\n");
    const rendered = renderMarkdownSafe(source).html;
    expect((rendered.match(/<ul>/g) ?? []).length).toBeLessThanOrEqual(10);
    expect((rendered.match(/<ul>/g) ?? []).length).toBe((rendered.match(/<\/ul>/g) ?? []).length);
    expect(rendered).toContain("item 59");
  });

  it("stays fast on a long structured document", () => {
    const source = Array.from({ length: 4000 }, (_, index) =>
      index % 4 === 0 ? `## Section ${index}` : index % 4 === 1 ? `- item ${index}` : index % 4 === 2 ? `  - nested ${index}` : "> quoted"
    ).join("\n");
    const started = Date.now();
    renderMarkdownSafe(source);
    expect(Date.now() - started).toBeLessThan(1000);
  });

  it("stays fast on a pathological run of markers and brackets", () => {
    const started = Date.now();
    renderMarkdownSafe("<".repeat(20000));
    renderMarkdownSafe("\\".repeat(20000));
    renderMarkdownSafe(">".repeat(20000));
    // Unmatched brackets are the shape that makes a link scan quadratic, with
    // and without a definition table to consult.
    renderMarkdownSafe("[".repeat(20000));
    renderMarkdownSafe(`[x]: docs/a.md\n\n${"[".repeat(20000)}`);
    renderMarkdownSafe(`${"[a](".repeat(5000)}`);
    expect(Date.now() - started).toBeLessThan(1000);
  });
});

describe("plain text extraction follows the new structure", () => {
  it("reads a nested list, a task list and a rule as separated words", () => {
    expect(markdownToPlainText("- outer\n  - inner")).toBe("outer inner");
    expect(markdownToPlainText("- [x] Reviewed\n- [ ] Pending")).toBe("Reviewed Pending");
    expect(markdownToPlainText("before\n\n---\n\nafter")).toBe("before after");
    expect(markdownToPlainText("Title\n=====\n\nBody.")).toBe("Title Body.");
    expect(markdownToPlainText("a <!-- hidden --> b")).toBe("a b");
  });
});
