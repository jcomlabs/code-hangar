import type { MarkdownLink } from "../../types";

/** Synthetic QA input only: not a startup fixture or native golden output.
 * Native expectations are source-audited hypotheses until Rust is executed. */
export interface MarkdownFidelityCase {
  id: string;
  source: string;
  browser: {
    includes: string[];
    excludes?: string[];
    headings?: string[];
    links?: MarkdownLink[];
  };
  nativeSourceExpectation: string;
}

export const MARKDOWN_FIDELITY_CORPUS: readonly MarkdownFidelityCase[] = [
  {
    id: "unicode-and-formatted-headings",
    source: "# Instalação **local** & `código`\n\n## 项目 文档\n\n## Instalação",
    browser: {
      includes: ["<h1>Instalação <strong>local</strong> &amp; <code>código</code></h1>", "<h2>项目 文档</h2>"],
      headings: ["Instalação local & código", "项目 文档", "Instalação"]
    },
    nativeSourceExpectation: "Native heading metadata accumulates visible text, not the raw emphasis/code markers, and the browser renderer now records the same. Outline DOM text is built from the rendered headings and is still tested separately."
  },
  {
    id: "setext-heading",
    // Closed: the underline used to be shown as literal text and the title was
    // missing from the outline entirely.
    source: "Instalação\n===========",
    browser: { includes: ["<h1>Instalação</h1>"], excludes: ["==="], headings: ["Instalação"] },
    nativeSourceExpectation: "CommonMark setext heading becomes h1 and enters the outline. The browser renderer now matches, underline text included."
  },
  {
    id: "emphasis",
    source: "*itálico* and _local_.",
    // This entry used to record the browser leaving both markers literal, with
    // the note below observing that native emits emphasis. That gap is closed:
    // the browser renderer now emits it too, conservatively (prose asterisks,
    // identifiers and globs are still left alone - see markdown.test.ts).
    browser: { includes: ["<em>itálico</em>", "<em>local</em>"], excludes: ["*itálico*"] },
    nativeSourceExpectation: "Native parser emits emphasis; the browser renderer now matches it for the single-marker form, and an existing Rust unit fixture already asserts the underscore form."
  },
  {
    id: "entities-smart-punctuation-and-hard-break",
    source: 'A &copy; "quote" -- ...  \nNext line.',
    // All three differences are closed. Hard break: two trailing spaces break
    // the line instead of being erased by trimEnd(). Smart punctuation: closed
    // from the OTHER side, because native stopped rewriting it. Entity
    // expansion: the browser renderer now resolves references too, which was
    // the last one standing. An entity is the author asking for a character,
    // not a character being replaced — and the decoded character is escaped
    // again on the way out, so resolving can never introduce markup.
    browser: { includes: ["A © &quot;quote&quot; -- ...<br />Next line."], excludes: ["&amp;copy;", "“", "–", "…"] },
    nativeSourceExpectation: "Native and browser now agree on all three: CommonMark hard breaks, punctuation left exactly as written (`--flag`, `-m \"message\"` and `{...rest}` reach the reader untouched, because in a reader for developer projects every mark is potentially syntax), and entity references resolved to the character the author asked for."
  },
  {
    id: "fenced-code-language-and-trailing-spaces",
    source: "```ts\nconst count = 1;  \n```",
    browser: { includes: ['<pre><code class="language-ts">const count = 1;  \n</code></pre>'] },
    nativeSourceExpectation: "Native source emits language-ts metadata and retains code whitespace. The browser fence fix now asserts this output too; native execution/copy remains separate evidence."
  },
  {
    id: "tilde-fence-containing-heading",
    source: "~~~md\n# Not a heading\n~~~",
    browser: { includes: ['<pre><code class="language-md"># Not a heading\n</code></pre>'], excludes: ["<h1>"], headings: [] },
    nativeSourceExpectation: "Native recognizes a tilde code fence: this is code, not a heading or outline entry. The browser fence fix now covers the same distinction."
  },
  {
    id: "indented-code",
    // Closed: four spaces used to produce a paragraph, so a code sample pasted
    // without a fence was reflowed as prose.
    source: "    const local = true;",
    browser: { includes: ["<pre><code>const local = true;\n</code></pre>"], excludes: ["<p>"] },
    nativeSourceExpectation: "Native CommonMark emits an indented code block. The browser renderer now emits one too, with the four-space prefix removed and the rest literal."
  },
  {
    id: "nested-unordered-list",
    // Closed: nesting used to be flattened, which turned a sub-point into a
    // sibling and changed what the list said.
    source: "- parent\n  - child\n- sibling",
    browser: { includes: ["<ul><li>parent<ul><li>child</li></ul></li><li>sibling</li></ul>"] },
    nativeSourceExpectation: "Native preserves parent/child list nesting. The browser renderer now nests the child list inside its parent item, as native does."
  },
  {
    id: "ordered-list-start",
    source: "7. Seven\n8. Eight",
    browser: { includes: ['<ol start="7"><li>Seven</li><li>Eight</li></ol>'] },
    nativeSourceExpectation: "Native emits ol start=7; the browser renderer now emits the same attribute, so a numbered excerpt keeps the author's numbering."
  },
  {
    id: "task-list",
    source: "- [x] Reviewed\n- [ ] Pending",
    browser: {
      includes: ['<li class="task-list-item"><input type="checkbox" disabled checked />Reviewed</li>', '<li class="task-list-item"><input type="checkbox" disabled />Pending</li>'],
      excludes: ["[x]", "[ ]"]
    },
    nativeSourceExpectation: "ENABLE_TASKLISTS emits disabled checked/unchecked input elements, and the browser renderer now matches. The boxes are deliberately disabled: this is a rendering of what the author wrote, not an editable checklist."
  },
  {
    id: "ordered-task-list",
    // UI-2: the browser renderer made boxes only in bullet lists; the native one
    // also in numbered lists. Both now do.
    source: "1. [x] Reviewed\n2. [ ] Pending",
    browser: {
      includes: ["<ol>", '<li class="task-list-item"><input type="checkbox" disabled checked />Reviewed</li>', '<li class="task-list-item"><input type="checkbox" disabled />Pending</li>'],
      excludes: ["[x]", "[ ]"]
    },
    nativeSourceExpectation: "ENABLE_TASKLISTS makes boxes in numbered lists as well (pinned in hangar-preview a_numbered_task_item_gets_its_box_too and the qa_markdown_corpus example); the browser renderer now matches."
  },
  {
    id: "multiline-quote",
    source: "> First line\n> Second line",
    browser: { includes: ["<blockquote><p>First line Second line</p></blockquote>"], excludes: ["</blockquote><blockquote>"] },
    nativeSourceExpectation: "Native uses one continuing blockquote. The browser renderer now collects the whole quote and renders it as blocks, so a quoted paragraph is no longer split per line."
  },
  {
    id: "table-alignment",
    source: "| Name | Count |\n| :--- | ---: |\n| Local | 7 |",
    browser: { includes: ['<th style="text-align: left">Name</th>', '<td style="text-align: right">7</td>'] },
    nativeSourceExpectation: "Native table cell alignment is emitted as text-align style. The TS renderer now preserves the same explicit alignment."
  },
  {
    id: "table-escaped-pipe",
    source: "| Name | Value |\n| --- | --- |\n| a\\|b | right |",
    browser: { includes: ["<td>a|b</td><td>right</td>"], excludes: ["<td>a\\</td>"] },
    nativeSourceExpectation: "Native keeps the escaped pipe within the first cell. The TS renderer now preserves that cell and the intended final cell too."
  },
  {
    id: "reference-link",
    // Closed: the reader used to be shown the source text of the reference, and
    // the link was missing from the document's relationship metadata.
    source: "Read [the guide][guide].\n\n[guide]: docs/guide.md",
    browser: {
      includes: ['<p>Read <a href="#" data-local-path="docs/guide.md">the guide</a>.</p>'],
      excludes: ["[the guide][guide]", "[guide]: docs/guide.md"],
      links: [{ label: "the guide", target: "docs/guide.md", isRemote: false }]
    },
    nativeSourceExpectation: "Native resolves reference definitions and collects one local link. The browser renderer now collects the definitions off the top of each block stream, fences excluded, and resolves the full, collapsed and shortcut forms."
  },
  {
    id: "link-balanced-parentheses",
    // Closed, and this one pointed somewhere the author never wrote: the target
    // was cut at the first `)` and the rest spilled into the text beside it.
    source: "[guide](docs/a(b).md#part)",
    browser: {
      includes: ['<p><a href="#" data-local-path="docs/a(b).md#part">guide</a></p>'],
      excludes: [".md#part)</p>"],
      links: [{ label: "guide", target: "docs/a(b).md#part", isRemote: false }]
    },
    nativeSourceExpectation: "Native CommonMark balances destination parentheses; the destination is docs/a(b).md#part, and the browser renderer now balances them too."
  },
  {
    id: "local-path-and-unicode-fragment",
    source: "[local](docs/guide.md#instala%C3%A7%C3%A3o) [section](#instalação)",
    browser: {
      includes: ['data-local-path="docs/guide.md#instala%C3%A7%C3%A3o"', 'data-local-path="#instalação"'],
      links: [{ label: "local", target: "docs/guide.md#instala%C3%A7%C3%A3o", isRemote: false }, { label: "section", target: "#instalação", isRemote: false }]
    },
    nativeSourceExpectation: "Both preserve local targets as metadata. Resolving files and focusing fragments belongs to the reader/backend; this parser test does not prove navigation."
  },
  {
    id: "local-and-remote-image-placeholders",
    source: "![local](docs/icon.png) ![remote](https://example.invalid/icon.png)",
    browser: { includes: ["Local image: docs/icon.png", "Remote image blocked"], excludes: ["<img", "src="] },
    nativeSourceExpectation: "Both intentionally produce placeholders, not image loading. A real image preview is not a supported claim from this corpus."
  },
  {
    id: "scheme-classification-difference",
    source: "[mail](mailto:reader@example.invalid) [file](file:///C:/sample/guide.md) [drive](C:/sample/guide.md)",
    browser: {
      includes: ['data-local-path="mailto:reader@example.invalid"', 'data-local-path="file:///C:/sample/guide.md"', 'data-local-path="C:/sample/guide.md"'],
      links: [{ label: "mail", target: "mailto:reader@example.invalid", isRemote: false }, { label: "file", target: "file:///C:/sample/guide.md", isRemote: false }, { label: "drive", target: "C:/sample/guide.md", isRemote: false }]
    },
    nativeSourceExpectation: "Native classifies a colon before the first slash as remote/inert. This boundary difference is documented, not changed; browser clicks cannot validate native destinations."
  },
  {
    id: "html-comment-containing-link",
    // Closed, and this one was a leak: the browser used to display the comment
    // AND collect the link the author had hidden inside it.
    source: "Before <!-- [hidden](docs/comment-only.md) --> after",
    browser: { includes: ["<p>Before  after</p>"], excludes: ["&lt;!--", "hidden", "comment-only"], links: [] },
    nativeSourceExpectation: "Native strips the comment before parsing; the hidden link is absent from both HTML and metadata. The browser renderer now runs the same line-based, fence-aware strip, so outline and relationship results agree."
  },
  {
    id: "raw-html-remains-text",
    source: '<script>synthetic()</script>\n\n<span id="custom">Custom</span>',
    browser: { includes: ["&lt;script&gt;", "&lt;span id=&quot;custom&quot;&gt;"], excludes: ["<script>", '<span id="custom">'] },
    nativeSourceExpectation: "Both escape raw HTML. Raw HTML id attributes are text, not native document anchors."
  },
  {
    id: "footnotes",
    source: "Text[^note].\n\n[^note]: Detail.",
    browser: { includes: ["Text[^note].", "[^note]: Detail."], excludes: ["footnote-reference", "footnote-definition"] },
    nativeSourceExpectation: "Native ENABLE_FOOTNOTES emits footnote-reference links and footnote-definition ids. Those DOM elements require native-derived reader acceptance."
  },
  {
    id: "truncated-mid-code-input",
    source: '```ts\nconst marker = "before the cut',
    browser: { includes: ['<pre><code class="language-ts">', "before the cut\n</code></pre>"] },
    nativeSourceExpectation: "Both render only their supplied input; preview state/truncated/limit are caller-owned and cannot be inferred from syntactically closed output HTML."
  },
  {
    id: "four-backtick-fence-comment-boundary",
    source: "````html\n```\n<!-- visible code example -->\n````",
    browser: { includes: ['<pre><code class="language-html">```\n&lt;!-- visible code example --&gt;\n</code></pre>'], headings: [], links: [] },
    nativeSourceExpectation: "Native source fix retains the outer fence delimiter/length, preserving this literal comment in code; compilation/runtime remain unexecuted. The browser now also keeps the shorter inner fence inside the same code block."
  },
  {
    id: "fence-mixed-and-content-suffixed-closers",
    source: "~~~~text\n```\n~~~\n~~~~ not a closer\n# still code\n~~~~~\n# Real heading",
    browser: {
      includes: ['<pre><code class="language-text">```\n~~~\n~~~~ not a closer\n# still code\n</code></pre><h1>Real heading</h1>'],
      headings: ["Real heading"], links: []
    },
    nativeSourceExpectation: "CommonMark fence closing requires the opening marker, at least its length and no trailing content. A later real heading must remain outside the code. Native runtime still requires independent execution."
  },
  {
    id: "unclosed-fence-no-invented-empty-line",
    source: "```text\nline with spaces  \n",
    browser: { includes: ['<pre><code class="language-text">line with spaces  \n</code></pre>'], excludes: ["spaces  \n\n"], headings: [], links: [] },
    nativeSourceExpectation: "Rendering closed HTML does not assert that the supplied file was complete. The final separator ends its code line; it does not invent another empty code line."
  },
  {
    id: "yaml-front-matter",
    // One Markdown file in eight under a real AI project folder opens with one:
    // skills, agents and commands all do. Parsed as Markdown it produced a stray
    // thematic break followed by a heading made of the file's own keys. Both
    // renderers now emit the same metadata block, which is why this case exists.
    source: "---\nname: code-review\ndescription: \"Reviews a change\"\n---\n\n# Title",
    browser: {
      includes: ["<div class=\"markdown-frontmatter\"><p class=\"markdown-frontmatter-label\">Front matter</p><dl><dt>name</dt><dd>code-review</dd><dt>description</dt><dd>Reviews a change</dd></dl></div>", "<h1>Title</h1>"],
      excludes: ["<hr", "<h2>"],
      headings: ["Title"]
    },
    nativeSourceExpectation: "Native splits the same header off before parsing and emits the identical block, so a skill or agent file reads as metadata plus document in both renderers."
  }
];
