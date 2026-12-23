import type { MarkdownLink } from "./types";
import { parseMarkdownTable, renderMarkdownTable } from "./markdownTables";
import { inlineCodeDelimiters, inlineCodeSpan } from "./markdownInlineCode";

export interface RenderedMarkdown {
  html: string;
  headings: string[];
  links: MarkdownLink[];
}

export interface MarkdownRenderOptions {
  localLinks?: "interactive" | "inert";
}

interface CodeFence {
  marker: "`" | "~";
  length: number;
  language: string;
}

interface BlockContext {
  headings: string[];
  links: MarkdownLink[];
  localLinkMode: "interactive" | "inert";
  quoteDepth: number;
}

/** `[guide]: docs/guide.md` definitions, keyed by normalised label. */
type LinkDefinitions = Map<string, string>;

const NO_DEFINITIONS: LinkDefinitions = new Map();

function normaliseLabel(label: string): string {
  return label.trim().toLowerCase().replace(/\s+/g, " ");
}

/** A definition line: `[label]: destination "optional title"`, indented by at
 * most three spaces. A `^` label is a footnote definition, which this renderer
 * does not resolve, so it stays visible text rather than silently disappearing. */
const LINK_DEFINITION = /^ {0,3}\[([^\]]+)\]:[ \t]*(\S+)(?:[ \t]+(?:"[^"]*"|'[^']*'|\([^)]*\)))?[ \t]*$/;

/** Collect and remove reference definitions before the blocks are parsed, so a
 * reference may be used before the definition that explains it - which is the
 * whole point of writing one. Fences are honoured: a definition inside a code
 * block is example text and stays exactly where the author put it. */
function takeLinkDefinitions(lines: string[]): { lines: string[]; definitions: LinkDefinitions } {
  let definitions: LinkDefinitions | null = null;
  const kept: string[] = [];
  let fence: CodeFence | null = null;
  for (const line of lines) {
    if (fence) {
      if (closesCodeFence(line, fence)) fence = null;
      kept.push(line);
      continue;
    }
    const opening = openingCodeFence(line);
    if (opening) {
      fence = opening;
      kept.push(line);
      continue;
    }
    const definition = LINK_DEFINITION.exec(line);
    if (definition && !definition[1].startsWith("^")) {
      definitions ??= new Map();
      // The first definition of a label wins, as CommonMark requires.
      const key = normaliseLabel(definition[1]);
      if (!definitions.has(key)) definitions.set(key, destinationOf(definition[2]));
      continue;
    }
    kept.push(line);
  }
  return definitions ? { lines: kept, definitions } : { lines, definitions: NO_DEFINITIONS };
}

interface ListFrame {
  kind: "ul" | "ol";
  indent: number;
  itemOpen: boolean;
  pendingBreak: boolean;
}

/** Carries a hard line break through renderInline. A document cannot forge it:
 * NUL is replaced with U+FFFD before a single line is parsed. */
const HARD_BREAK = "\u0000";

/** This renderer is synchronous and blocks painting, so every nested structure
 * is bounded. A pasted transcript must not be able to freeze the window with a
 * line of ">>>>>" or a thousand spaces of indentation. */
const MAX_QUOTE_DEPTH = 8;
const MAX_LIST_DEPTH = 10;

function openingCodeFence(rawLine: string): CodeFence | null {
  // Retain this small renderer's existing leading-whitespace admission. General
  // indented-code/list-container parsing is intentionally outside this change.
  const match = /^(`{3,}|~{3,})(.*)$/.exec(rawLine.trimStart());
  if (!match) return null;
  const marker = match[1][0] as CodeFence["marker"];
  // Backticks in a backtick fence's info string make it ordinary text, not a
  // fence opener. Tilde info strings may contain literal backticks.
  if (marker === "`" && match[2].includes("`")) return null;
  return { marker, length: match[1].length, language: match[2].trim().split(/\s+/, 1)[0] ?? "" };
}

function closesCodeFence(rawLine: string, fence: CodeFence): boolean {
  const match = /^(`{3,}|~{3,})[ \t]*$/.exec(rawLine.trimStart());
  return Boolean(match && match[1][0] === fence.marker && match[1].length >= fence.length);
}

/** Strip `>` quote markers from the start of a line, counting them, so a fence
 * inside a quote is recognised as the fence it is. */
function quotedContent(line: string): { depth: number; content: string } {
  let depth = 0;
  let content = line;
  for (;;) {
    const marker = /^ {0,3}>[ \t]?/.exec(content);
    if (!marker) return { depth, content };
    depth += 1;
    content = content.slice(marker[0].length);
  }
}

/** Copy one line outside any comment, removing `<!-- ... -->` but never inside
 * a backtick code span: `<!--` written as code is code the author wants shown.
 * Returns whether a comment is still open at the end of the line.
 *
 * One pass per line: each search runs on from where the last one stopped, and
 * a code span finds its closing run in an index built once for the line.
 * Searching the rest of the line again at every backtick made a 1 MB line of
 * code spans take about 2 s once the document held a single comment. */
function stripCommentsFromLine(line: string, inComment: boolean): { text: string; inComment: boolean } {
  let out = "";
  let position = 0;
  // The next `<!--` and the next backtick at or after `position`, or -1 when
  // there is none; -2 until first looked for. Both only move forward.
  let comment = -2;
  let tick = -2;
  let codeRuns: Map<number, number[]> | null = null;
  for (;;) {
    if (inComment) {
      const end = line.indexOf("-->", position);
      if (end === -1) {
        // The comment runs past this line; keep the line ending so the blocks
        // above and below it are still separated.
        if (position < line.length && line.endsWith("\n")) out += "\n";
        return { text: out, inComment: true };
      }
      position = end + 3;
      inComment = false;
      continue;
    }
    if (comment !== -1 && comment < position) comment = line.indexOf("<!--", position);
    if (tick !== -1 && tick < position) tick = line.indexOf("`", position);
    if (tick !== -1 && (comment === -1 || tick < comment)) {
      // The matching closer is a run of exactly the same length; without one,
      // the opening run is literal text.
      codeRuns ??= inlineCodeDelimiters(line);
      const through = inlineCodeSpan(line, tick, codeRuns).end;
      out += line.slice(position, through);
      position = through;
      continue;
    }
    if (comment === -1) return { text: out + line.slice(position), inComment: false };
    out += line.slice(position, comment);
    position = comment + 4;
    inComment = true;
  }
}

/** Remove HTML comments before parsing, line by line. A note the author hid
 * must never be displayed and never contribute a link. What is code keeps its
 * comment syntax visible, so a document about HTML still reads correctly:
 * fences (also inside a quote), indented code and backtick code spans. The
 * native renderer gets the same result from its parser's events, except on a
 * line that starts with `<!--`: CommonMark makes that line an HTML block, so the
 * native renderer shows the rest of it as plain text with every comment removed,
 * even one in backticks, while this renderer reads it as Markdown. Such lines
 * are pinned in markdown-scaling.test.ts, not in the parity corpus. */
function stripHtmlComments(markdown: string): string {
  if (!markdown.includes("<!--")) return markdown;
  let out = "";
  let fence: { marker: string; length: number; depth: number } | null = null;
  let inComment = false;
  // Indented code cannot interrupt a paragraph or continue a list item, which
  // is also the rule renderBlocks applies.
  let paragraphOpen = false;
  let inList = false;
  let inIndentedCode = false;

  for (const line of markdown.split(/(?<=\n)/)) {
    if (!inComment) {
      const body = line.replace(/\r?\n$/, "");
      const { depth, content } = quotedContent(body);
      const trimmed = content.trimStart();
      const marker = trimmed[0];
      let markerLength = 0;
      if (marker === "`" || marker === "~") while (trimmed[markerLength] === marker) markerLength += 1;
      if (fence !== null && depth < fence.depth) fence = null; // the quote ended, and its fence with it
      if (fence !== null) {
        // An inner example fence is still code: only a matching delimiter with
        // enough markers and no trailing content closes the outer fence.
        if (marker === fence.marker && markerLength >= fence.length && trimmed.slice(markerLength).trim() === "") fence = null;
        out += line;
        continue;
      }
      if (markerLength >= 3) {
        fence = { marker, length: markerLength, depth };
        paragraphOpen = false;
        inIndentedCode = false;
        out += line;
        continue;
      }
      const blank = body.trim() === "";
      if (!blank && /^(?: {4}|\t)/.test(body) && (inIndentedCode || (!paragraphOpen && !inList))) {
        inIndentedCode = true;
        out += line;
        continue;
      }
      if (blank) {
        paragraphOpen = false;
      } else {
        inIndentedCode = false;
        if (/^\s*(?:[-+*]|\d{1,9}[.)])[ \t]/.test(body)) {
          inList = true;
          paragraphOpen = false;
        } else if (!/^\s/.test(body) && !paragraphOpen) {
          // A new unindented block after a blank line ends any list.
          inList = false;
        }
        if (!inList) paragraphOpen = !/^#{1,6}(?:\s|$)/.test(trimmed);
      }
    }
    const stripped = stripCommentsFromLine(line, inComment);
    out += stripped.text;
    inComment = stripped.inComment;
  }
  return out;
}
/** A `key: value` line with nothing indented in front of it. */
const FRONT_MATTER_ENTRY = /^([A-Za-z0-9_][A-Za-z0-9_.-]*):[ \t]*(.*)$/;

/** The YAML block some Markdown files open with. It is metadata, not prose: many
 * files in AI project folders start with one, and parsing it as Markdown
 * produces a stray rule followed by a heading made of its own keys. */
function takeFrontMatter(lines: string[]): { lines: string[]; block: string } {
  if (lines[0]?.trim() !== "---") return { lines, block: "" };
  const end = lines.findIndex((line, index) => index > 0 && (line.trim() === "---" || line.trim() === "..."));
  // An opening fence with no closing one is not front matter; it is a document
  // that happens to start with a thematic break.
  if (end < 1) return { lines, block: "" };

  const entries = lines.slice(1, end);
  const pairs: [string, string][] = [];
  let flat = entries.length > 0;
  for (const entry of entries) {
    if (entry.trim().length === 0) continue;
    const match = FRONT_MATTER_ENTRY.exec(entry);
    if (!match) {
      // Nested or list-shaped YAML is shown verbatim rather than flattened into
      // pairs it does not have.
      flat = false;
      break;
    }
    pairs.push([match[1], unquote(match[2].trim())]);
  }

  const body = flat && pairs.length > 0
    ? `<dl>${pairs.map(([key, value]) => `<dt>${escapeHtml(key)}</dt><dd>${escapeHtml(value)}</dd>`).join("")}</dl>`
    : `<pre><code>${entries.map((entry) => `${escapeHtml(entry)}\n`).join("")}</code></pre>`;
  return {
    lines: lines.slice(end + 1),
    block: `<div class="markdown-frontmatter"><p class="markdown-frontmatter-label">Front matter</p>${body}</div>`
  };
}

function unquote(value: string): string {
  const quote = value[0];
  return (quote === '"' || quote === "'") && value.length > 1 && value.endsWith(quote)
    ? value.slice(1, -1)
    : value;
}

export function renderMarkdownSafe(markdown: string, options: MarkdownRenderOptions = {}): RenderedMarkdown {
  const headings: string[] = [];
  const links: MarkdownLink[] = [];
  // A leading byte order mark is an encoding signature, not text; the native
  // renderer drops it the same way.
  const unmarked = markdown.startsWith("\uFEFF") ? markdown.slice(1) : markdown;
  const source = stripHtmlComments(unmarked.includes(HARD_BREAK) ? unmarked.replaceAll(HARD_BREAK, "\uFFFD") : unmarked);
  const allLines = source.split(/\r\n|\r|\n/);
  // split() invents one empty line after the final separator. Keeping it would
  // append a blank code line that was never present in an unclosed input fence.
  if (allLines.at(-1) === "" && /[\r\n]$/.test(source)) allLines.pop();
  const { lines, block } = takeFrontMatter(allLines);

  const html = block + renderBlocks(lines, {
    headings,
    links,
    localLinkMode: options.localLinks ?? "interactive",
    quoteDepth: 0
  });
  return { html, headings, links };
}

function renderBlocks(sourceLines: string[], context: BlockContext): string {
  const { lines, definitions } = takeLinkDefinitions(sourceLines);
  const html: string[] = [];
  const paragraph: string[] = [];
  const paragraphBreaks: boolean[] = [];
  const listStack: ListFrame[] = [];
  let codeFence: CodeFence | null = null;
  let blankPending = false;

  const inline = (text: string) =>
    renderInline(text, context.links, context.localLinkMode, definitions).replaceAll(HARD_BREAK, "<br />");

  const flushParagraph = () => {
    if (paragraph.length === 0) return;
    // The lines are joined BEFORE rendering, so emphasis, a link or a code span
    // that wraps across two source lines still resolves as one run.
    let joined = paragraph[0];
    for (let index = 1; index < paragraph.length; index += 1) {
      joined += paragraphBreaks[index - 1] ? HARD_BREAK : " ";
      joined += paragraph[index];
    }
    paragraph.length = 0;
    paragraphBreaks.length = 0;
    html.push(`<p>${inline(joined)}</p>`);
  };

  const closeItem = (frame: ListFrame) => {
    if (!frame.itemOpen) return;
    html.push("</li>");
    frame.itemOpen = false;
  };

  const closeLists = () => {
    while (listStack.length > 0) {
      const frame = listStack.pop() as ListFrame;
      closeItem(frame);
      html.push(`</${frame.kind}>`);
    }
    blankPending = false;
  };

  const endBlock = () => {
    flushParagraph();
    closeLists();
  };

  for (let lineIndex = 0; lineIndex < lines.length; lineIndex += 1) {
    const rawLine = lines[lineIndex];

    if (codeFence) {
      if (closesCodeFence(rawLine, codeFence)) {
        html.push("</code></pre>");
        codeFence = null;
      } else {
        // No Markdown, links, comments or HTML are interpreted inside code.
        // Preserve leading/trailing spaces and tabs; display line endings as LF.
        html.push(`${escapeHtml(rawLine)}\n`);
      }
      continue;
    }

    const opening = openingCodeFence(rawLine);
    if (opening) {
      endBlock();
      const language = opening.language ? ` class="language-${escapeAttr(opening.language)}"` : "";
      html.push(`<pre><code${language}>`);
      codeFence = opening;
      continue;
    }

    const line = rawLine.trimEnd();
    const trimmed = line.trimStart();
    // Both of CommonMark's hard-break spellings, read from the RAW line: it is
    // trimEnd() that destroys the two trailing spaces meaning "break here".
    const backslashBreak = trimmed.length > 0 && /(^|[^\\])\\$/.test(line);
    const hardBreak = trimmed.length > 0 && (/ {2,}$/.test(rawLine) || backslashBreak);
    const content = backslashBreak ? trimmed.slice(0, -1) : trimmed;

    const table = parseMarkdownTable(lines, lineIndex);
    if (table) {
      endBlock();
      html.push(renderMarkdownTable(table, (cell) => inline(cell)));
      lineIndex = table.endIndex;
      continue;
    }

    if (trimmed.length === 0) {
      flushParagraph();
      // A blank line does not end a list on its own. Ending it here restarted
      // `1. a` / (blank) / `2. b` at one, which silently renumbered the steps.
      blankPending = listStack.length > 0;
      continue;
    }

    // An indented code block. It may interrupt neither a paragraph nor a list,
    // which is what keeps wrapped prose and indented continuations out of <pre>.
    if (paragraph.length === 0 && listStack.length === 0 && /^(?: {4}|\t)/.test(rawLine)) {
      const body: string[] = [];
      let cursor = lineIndex;
      while (cursor < lines.length) {
        const candidate = lines[cursor];
        if (candidate.trim().length === 0) {
          // A blank line belongs to the block only when indented code resumes.
          let lookahead = cursor + 1;
          while (lookahead < lines.length && lines[lookahead].trim().length === 0) lookahead += 1;
          if (lookahead >= lines.length || !/^(?: {4}|\t)/.test(lines[lookahead])) break;
          for (let blank = cursor; blank < lookahead; blank += 1) body.push("");
          cursor = lookahead;
          continue;
        }
        if (!/^(?: {4}|\t)/.test(candidate)) break;
        body.push(candidate.replace(/^(?: {4}|\t)/, ""));
        cursor += 1;
      }
      html.push(`<pre><code>${body.map((codeLine) => `${escapeHtml(codeLine)}\n`).join("")}</code></pre>`);
      lineIndex = cursor - 1;
      continue;
    }

    const heading = /^(#{1,6})\s+(.+)$/.exec(trimmed);
    if (heading) {
      endBlock();
      const level = heading[1].length;
      // `## Heading ##` is one heading: the closing run is syntax, not title.
      const text = heading[2].replace(/\s+#+$/, "").trim();
      const body = inline(text);
      // A heading is called by what the reader sees, not by its source: the
      // outline used to read "Install **now**" instead of "Install now".
      context.headings.push(visibleText(body));
      html.push(`<h${level}>${body}</h${level}>`);
      continue;
    }

    // A setext underline titles the PRECEDING paragraph, so it can only be
    // resolved while that paragraph is still pending.
    const setext = /^(=+|-+)$/.exec(trimmed);
    if (setext && paragraph.length > 0 && listStack.length === 0) {
      const level = setext[1][0] === "=" ? 1 : 2;
      const text = paragraph.join(" ");
      paragraph.length = 0;
      paragraphBreaks.length = 0;
      const body = inline(text);
      context.headings.push(visibleText(body));
      html.push(`<h${level}>${body}</h${level}>`);
      continue;
    }

    // A thematic break, in all three spellings and with the spaced forms. AI
    // answers use it to separate sections; a literal "---" line is not one.
    if (/^(?:-{3,}|\*{3,}|_{3,})$/.test(trimmed.replace(/[ \t]/g, ""))) {
      endBlock();
      html.push("<hr />");
      continue;
    }

    const unorderedItem = /^[-+*][ \t]+(.+)$/.exec(trimmed);
    const orderedItem = unorderedItem ? null : /^(\d{1,9})[.)][ \t]+(.+)$/.exec(trimmed);
    if (unorderedItem || orderedItem) {
      flushParagraph();
      blankPending = false;
      const kind = unorderedItem ? "ul" : "ol";
      const itemBody = unorderedItem ? unorderedItem[1] : (orderedItem as RegExpExecArray)[2];
      const firstNumber = orderedItem ? Number(orderedItem[1]) : 1;
      const startAttribute = kind === "ol" && firstNumber !== 1 ? ` start="${firstNumber}"` : "";
      const leading = line.slice(0, line.length - trimmed.length);
      const indent = leading.replaceAll("\t", "    ").length;

      // Close every list deeper than this item before deciding where it belongs.
      while (listStack.length > 0 && indent < listStack[listStack.length - 1].indent) {
        const frame = listStack.pop() as ListFrame;
        closeItem(frame);
        html.push(`</${frame.kind}>`);
      }
      const top = listStack[listStack.length - 1];
      if (!top || (indent >= top.indent + 2 && listStack.length < MAX_LIST_DEPTH)) {
        // A nested list lives INSIDE the item above it, so that item stays open.
        listStack.push({ kind, indent, itemOpen: false, pendingBreak: false });
        html.push(`<${kind}${startAttribute}>`);
      } else {
        closeItem(top);
        if (top.kind !== kind) {
          html.push(`</${top.kind}>`);
          listStack.pop();
          listStack.push({ kind, indent: top.indent, itemOpen: false, pendingBreak: false });
          html.push(`<${kind}${startAttribute}>`);
        }
      }

      // A task item is a checkbox the reader can see but not change: this is a
      // rendering of what the author wrote, never an editable checklist.
      // In a numbered list too, as the native renderer does.
      const task = /^\[([ xX])\][ \t]+(.+)$/.exec(itemBody);
      const frame = listStack[listStack.length - 1];
      if (task) {
        const checked = task[1] === " " ? "" : " checked";
        html.push(`<li class="task-list-item"><input type="checkbox" disabled${checked} />${inline(task[2])}`);
      } else {
        html.push(`<li>${inline(itemBody)}`);
      }
      frame.itemOpen = true;
      frame.pendingBreak = hardBreak;
      continue;
    }

    if (trimmed.startsWith(">")) {
      endBlock();
      // Collect the whole quote, strip ONE marker level, and render the result
      // as blocks. Nesting, lists and headings inside a quote then work by
      // construction instead of each line becoming its own quoted paragraph.
      const quoted: string[] = [];
      let cursor = lineIndex;
      while (cursor < lines.length) {
        const inner = lines[cursor].trimStart();
        if (inner.startsWith(">")) {
          quoted.push(inner.replace(/^>[ \t]?/, ""));
          cursor += 1;
          continue;
        }
        // A lazy continuation line belongs to the quoted paragraph above it.
        if (inner.trim().length > 0 && (quoted[quoted.length - 1] ?? "").trim().length > 0) {
          quoted.push(inner);
          cursor += 1;
          continue;
        }
        break;
      }
      // The child would sit one level deeper; recurse only while that stays
      // under the cap, so the whole quote is at most MAX_QUOTE_DEPTH deep.
      const body = context.quoteDepth + 1 < MAX_QUOTE_DEPTH
        ? renderBlocks(quoted, { ...context, quoteDepth: context.quoteDepth + 1 })
        : `<p>${inline(quoted.join(" "))}</p>`;
      html.push(`<blockquote>${body}</blockquote>`);
      lineIndex = cursor - 1;
      continue;
    }

    const openFrame = listStack[listStack.length - 1];
    if (openFrame?.itemOpen && !blankPending) {
      // A wrapped bullet is still the same bullet. Without this, the second line
      // of every long list item became a paragraph below the list.
      html.push(openFrame.pendingBreak ? "<br />" : " ");
      html.push(inline(content));
      openFrame.pendingBreak = hardBreak;
      continue;
    }

    closeLists();
    paragraph.push(content);
    paragraphBreaks.push(hardBreak);
  }

  flushParagraph();
  closeLists();
  if (codeFence) html.push("</code></pre>");

  return html.join("");
}

export function markdownToPlainText(markdown: string): string {
  const generatedHtml = renderMarkdownSafe(markdown).html;
  // Block boundaries become a space, opening tags included: a nested list's
  // `</li><ul><li>` has no closing tag between the two words, so stripping only
  // closers ran "outer" and "inner" together in every search snippet. Inline
  // tags are removed without a space, so emphasis never splits a word.
  const withoutTags = generatedHtml
    .replace(/<\/?(?:h[1-6]|pre|p|li|tr|th|thead|tbody|td|table|ul|ol|dl|dt|dd|blockquote|hr|br|div|input)(?=[\s/>])[^>]*>/g, " ")
    .replace(/<[^>]+>/g, "");
  return unescapeHtml(withoutTags).replace(/\s+/g, " ").trim();
}

/** The text a reader sees in a rendered inline run, with no tags and no
 * escapes. Safe by construction: it is applied to this renderer's own output. */
function visibleText(inlineHtml: string): string {
  return unescapeHtml(inlineHtml.replace(/<[^>]+>/g, "")).trim();
}

function unescapeHtml(input: string): string {
  return input
    .replaceAll("&quot;", '"')
    .replaceAll("&#39;", "'")
    .replaceAll("&#96;", "`")
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&amp;", "&");
}

/** CommonMark's escapable set. A backslash before any of these means the literal
 * character, and the backslash itself is not shown. The backtick is deliberately
 * absent: this renderer indexes every backtick run once, up front, and consuming
 * one here would leave that index pointing at the wrong delimiters. */
const ESCAPABLE = new Set("\\*_{}[]()#+-.!|<>~\"'$%&,/:;=?@^".split(""));

/** `<https://host/path>` and `<name@host>`. Bounded and sticky so a line full of
 * angle brackets stays linear. */
const AUTOLINK = /<([A-Za-z][A-Za-z0-9+.-]{1,31}:[^<>\s]{0,512}|[^\s<>@]{1,64}@[^\s<>@]{1,64}\.[^\s<>@]{1,64})>/y;

function renderInline(input: string, links: MarkdownLink[], localLinkMode: "interactive" | "inert", definitions: LinkDefinitions = NO_DEFINITIONS): string {
  let output = "";
  let index = 0;
  const codeRuns = inlineCodeDelimiters(input);
  // Built on the first opener of each kind, once for this whole run of text.
  let starClosers: Int32Array | null = null;
  let underscoreClosers: Int32Array | null = null;
  const emphasisClosersFor = (marker: "*" | "_") => marker === "*"
    ? (starClosers ??= emphasisClosers(input, "*"))
    : (underscoreClosers ??= emphasisClosers(input, "_"));

  while (index < input.length) {
    // An escape is resolved FIRST, so nothing below can claim the character it
    // protects. Without this, `\*not italic\*` became emphasis with the
    // backslashes still on show: the reader saw the opposite of the text.
    if (input[index] === "\\" && ESCAPABLE.has(input[index + 1] ?? "")) {
      output += escapeHtml(input[index + 1]);
      index += 2;
      continue;
    }

    if (input[index] === "`") {
      const span = inlineCodeSpan(input, index, codeRuns);
      output += span.body === null ? escapeHtml(input.slice(index, span.end)) : `<code>${escapeHtml(span.body)}</code>`;
      index = span.end;
      continue;
    }

    const strongMarker = input.startsWith("**", index) ? "**" : input.startsWith("__", index) ? "__" : null;
    if (strongMarker) {
      const end = input.indexOf(strongMarker, index + strongMarker.length);
      if (end > index + strongMarker.length) {
        output += `<strong>${renderInline(input.slice(index + strongMarker.length, end), links, localLinkMode, definitions)}</strong>`;
        index = end + strongMarker.length;
        continue;
      }
    }

    if (input.startsWith("~~", index)) {
      const end = input.indexOf("~~", index + 2);
      if (end > index + 2) {
        output += `<del>${renderInline(input.slice(index + 2, end), links, localLinkMode, definitions)}</del>`;
        index = end + 2;
        continue;
      }
    }

    const emphasis = parseEmphasis(input, index, emphasisClosersFor);
    if (emphasis) {
      output += `<em>${renderInline(emphasis.content, links, localLinkMode, definitions)}</em>`;
      index = emphasis.end;
      continue;
    }

    // A bare URL in angle brackets is a link, and goes through exactly the same
    // policy as any other: a remote one stays inert and is never fetched.
    if (input[index] === "<") {
      AUTOLINK.lastIndex = index;
      const match = AUTOLINK.exec(input);
      if (match) {
        const label = match[1];
        const target = label.includes(":") ? label : `mailto:${label}`;
        const remote = isRemoteTarget(target);
        links.push({ label, target, isRemote: remote });
        output += remote
          ? `<span class="preview-remote-link" data-help="Web links are turned off here. Code Hangar never opens a web address from a preview.">${escapeHtml(label)}</span>`
          : localLinkMode === "inert"
            ? `<span class="preview-local-link-inert">${escapeHtml(label)}</span>`
            : `<a href="#" data-local-path="${escapeAttr(target)}">${escapeHtml(label)}</a>`;
        index += match[0].length;
        continue;
      }
    }

    const image = parseTarget(input, index, true) ?? parseReference(input, index, true, definitions);
    if (image) {
      const remote = isRemoteTarget(image.target);
      links.push({ label: image.label, target: image.target, isRemote: remote });
      output += remote
        ? `<span class="preview-blocked-inline">Remote image blocked</span>`
        : `<span class="preview-local-image">Local image: ${escapeHtml(image.target)}</span>`;
      index = image.end;
      continue;
    }

    const link = parseTarget(input, index, false) ?? parseReference(input, index, false, definitions);
    if (link) {
      const remote = isRemoteTarget(link.target);
      links.push({ label: link.label, target: link.target, isRemote: remote });
      output += remote
        ? `<span class="preview-remote-link" data-help="Web links are turned off here. Code Hangar never opens a web address from a preview.">${escapeHtml(link.label)}</span>`
        : localLinkMode === "inert"
          ? `<span class="preview-local-link-inert">${escapeHtml(link.label)}</span>`
          : `<a href="#" data-local-path="${escapeAttr(link.target)}">${escapeHtml(link.label)}</a>`;
      index = link.end;
      continue;
    }

    if (input[index] === "&") {
      const resolved = entityAt(input, index);
      if (resolved) {
        output += escapeHtml(resolved.character);
        index = resolved.end;
        continue;
      }
    }

    output += escapeHtml(input[index]);
    index += 1;
  }

  return output;
}

/** Named references worth resolving. A short list on purpose, not the whole
 * HTML5 table: these are what documents actually contain, and a name this does
 * not know is left exactly as the author typed it instead of being guessed at.
 *
 * Why resolve at all: the native renderer does (`&copy;` reaches the reader as
 * ©), and two readers of one document must not disagree about what it says.
 *
 * Why it cannot be an injection route: the decoded character is escaped again
 * on the way out, so `&lt;` becomes `<` becomes `&lt;`. Resolving changes what
 * the reader SEES and never the shape of the HTML. This also runs only in the
 * inline text scanner — code spans and fenced blocks are consumed before it,
 * which is what CommonMark requires. */
const NAMED_ENTITIES: Record<string, string> = {
  amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " ",
  copy: "©", reg: "®", trade: "™", hellip: "…",
  mdash: "—", ndash: "–", laquo: "«", raquo: "»",
  ldquo: "“", rdquo: "”", lsquo: "‘", rsquo: "’",
  deg: "°", plusmn: "±", times: "×", divide: "÷",
  middot: "·", bull: "•", dagger: "†", sect: "§",
  para: "¶", micro: "µ", euro: "€", pound: "£",
  yen: "¥", cent: "¢", frac12: "½", frac14: "¼",
  sup2: "²", sup3: "³", larr: "←", rarr: "→",
  uarr: "↑", darr: "↓", harr: "↔", ne: "≠",
  le: "≤", ge: "≥", infin: "∞", alpha: "α",
  beta: "β", gamma: "γ", pi: "π", mu: "μ",
  omega: "ω"
};

const ENTITY = /&(?:#(\d{1,7})|#[xX]([0-9a-fA-F]{1,6})|([a-zA-Z][a-zA-Z0-9]{1,31}));/y;

function entityAt(input: string, index: number): { character: string; end: number } | null {
  ENTITY.lastIndex = index;
  const match = ENTITY.exec(input);
  if (!match) return null;
  const [, decimal, hex, name] = match;
  if (name !== undefined) {
    // Only its own names: "&constructor;" isn't one.
    const character = Object.hasOwn(NAMED_ENTITIES, name) ? NAMED_ENTITIES[name] : undefined;
    return character === undefined ? null : { character, end: ENTITY.lastIndex };
  }
  const code = Number.parseInt(decimal ?? hex ?? "", decimal !== undefined ? 10 : 16);
  // CommonMark: NUL, a lone surrogate and anything past the last code point all
  // become the replacement character rather than being dropped or thrown.
  const character = !Number.isFinite(code) || code === 0 || code > 0x10ffff
    || (code >= 0xd800 && code <= 0xdfff)
    ? "�"
    : String.fromCodePoint(code);
  return { character, end: ENTITY.lastIndex };
}

/** The longest run of text a single emphasis marker will look across. */
const EMPHASIS_SPAN_LIMIT = 500;

function isWordCharacter(value: string | undefined) {
  return value !== undefined && /[\p{L}\p{N}]/u.test(value);
}

/** Where the closing-marker scan that reaches each position of `input` stops:
 * the index of the closing `marker`, or -1 where the scan gives up first (or
 * runs out of text).
 *
 * The scan looks for the closing marker one character at a time, and what it
 * does next depends only on where it is, never on where it started. So one pass
 * from the right answers it for every opener in the run at once. Scanning
 * forward from each opener instead cost up to EMPHASIS_SPAN_LIMIT steps per
 * marker: a 1 MB line of unpaired `*` took over a second, and could be made
 * worse with a far-away backtick. */
function emphasisClosers(input: string, marker: "*" | "_"): Int32Array {
  const closers = new Int32Array(input.length + 1).fill(-1);
  // The nearest backtick after `position`, or -1.
  let nextTick = -1;
  for (let position = input.length - 1; position >= 0; position -= 1) {
    const character = input[position];
    let closer: number;
    if (character === "\\" && ESCAPABLE.has(input[position + 1] ?? "")) {
      // An escaped marker is literal text and cannot close the run.
      closer = closers[position + 2];
    } else if (character === "`") {
      // Step over a code span rather than closing inside it: `*see `a.ts` here*`
      // is emphasis around code, while the `*` in "a*b `c*d`" belongs to the
      // code. With no later backtick there is nothing to step over: give up.
      closer = nextTick === -1 ? -1 : closers[nextTick + 1];
      nextTick = position;
    } else if (character !== marker) {
      closer = closers[position + 1];
    } else if (input[position + 1] === marker) {
      // A doubled marker inside is strong emphasis; step over it and keep
      // looking, so `*a **b** c*` still closes on its own final marker.
      closer = closers[position + 2];
    } else if (/\s/.test(input[position - 1])) {
      closer = closers[position + 1];
    } else if (isWordCharacter(input[position + 1])) {
      // A closing marker must end at a word boundary too. Scanning past a
      // candidate that fails this would swallow the text between two unrelated
      // runs, so give up instead: `*a*b*c*` stays literal rather than becoming a
      // single mangled run, and the asterisks in `**/*.spec.ts and 2*3*4` never
      // find a partner.
      closer = -1;
    } else {
      closer = position;
    }
    closers[position] = closer;
  }
  return closers;
}

// Single-marker emphasis, deliberately conservative: ordinary prose keeps its
// literal asterisks, identifiers keep their underscores, and glob patterns like
// `**/*.spec.ts` are left alone. Double markers are handled by the caller before
// this runs, so `**bold**` and `__bold__` never arrive here.
function parseEmphasis(
  input: string,
  index: number,
  closersFor: (marker: "*" | "_") => Int32Array
): { content: string; end: number } | null {
  const marker = input[index];
  if (marker !== "*" && marker !== "_") return null;

  // An opening marker must hug the text it emphasises...
  const opener = input[index + 1];
  if (opener === undefined || opener === marker || /\s/.test(opener)) return null;
  // ...must not sit inside a word (`2*3*4` is arithmetic, `scan_root_id` is an
  // identifier)...
  if (isWordCharacter(input[index - 1])) return null;
  // ...and must not trail a marker of its own kind, which is what makes the `/`
  // in `**/*.spec.ts` look like emphasised text.
  if (input[index - 1] === marker) return null;

  // Emphasis is a phrase, not a chapter: its closing marker must come within
  // EMPHASIS_SPAN_LIMIT characters. Measured before this bound existed: 15 KB
  // of "*a " cost ~180ms, because renderMarkdownSafe runs synchronously on the
  // render thread and each opener searched the rest of the text.
  const closer = closersFor(marker)[index + 1];
  if (closer === -1 || closer >= index + 1 + EMPHASIS_SPAN_LIMIT) return null;
  return { content: input.slice(index + 1, closer), end: closer + 1 };
}

/** How far a bracket or a destination will be followed. Past this the text is
 * left literal: a line of unmatched brackets must not cost a rescan each time. */
const TARGET_SPAN_LIMIT = 2048;

function closingBracket(input: string, from: number): number {
  // Look only inside the window: searching the whole remaining text made a line
  // of unclosed `[` quadratic even though the answer past the window is -1.
  const end = input.slice(from, from + TARGET_SPAN_LIMIT + 1).indexOf("]");
  return end < 0 ? -1 : from + end;
}

function parseTarget(input: string, index: number, image: boolean): { label: string; target: string; end: number } | null {
  const start = image ? "![" : "[";
  if (!input.startsWith(start, index)) return null;
  const labelStart = index + start.length;
  const labelEnd = closingBracket(input, labelStart);
  if (labelEnd < 0 || input[labelEnd + 1] !== "(") return null;

  // A destination may contain balanced parentheses. Stopping at the first `)`
  // cut `docs/a(b).md#part` down to `docs/a(b` and spilled `.md#part)` into the
  // text next to the link, so the reader saw a broken name and followed a
  // target that was never written.
  const targetStart = labelEnd + 2;
  const limit = Math.min(input.length, targetStart + TARGET_SPAN_LIMIT);
  let depth = 1;
  let cursor = targetStart;
  while (cursor < limit) {
    const character = input[cursor];
    if (character === "\\" && cursor + 1 < limit) cursor += 1;
    else if (character === "(") depth += 1;
    else if (character === ")" && --depth === 0) break;
    cursor += 1;
  }
  if (depth !== 0 || cursor >= limit) return null;

  return {
    label: input.slice(labelStart, labelEnd),
    target: destinationOf(input.slice(targetStart, cursor)),
    end: cursor + 1
  };
}

/** `[the guide][guide]`, `[the guide][]` and the shortcut `[guide]`, resolved
 * against the definitions collected off the top of this block stream. Without
 * this, a reference link was shown to the reader as its own source text. */
function parseReference(
  input: string,
  index: number,
  image: boolean,
  definitions: LinkDefinitions
): { label: string; target: string; end: number } | null {
  if (definitions.size === 0) return null;
  const start = image ? "![" : "[";
  if (!input.startsWith(start, index)) return null;
  const textStart = index + start.length;
  const textEnd = closingBracket(input, textStart);
  if (textEnd < 0) return null;
  const text = input.slice(textStart, textEnd);

  // `[text][label]` names its definition; `[text][]` and `[label]` are the
  // text itself. A collapsed or shortcut form ends where its only bracket does.
  let label = text;
  let end = textEnd + 1;
  if (input[textEnd + 1] === "[") {
    const labelEnd = closingBracket(input, textEnd + 2);
    if (labelEnd < 0) return null;
    const explicit = input.slice(textEnd + 2, labelEnd);
    if (explicit.trim().length > 0) label = explicit;
    end = labelEnd + 1;
  }

  const target = definitions.get(normaliseLabel(label));
  return target === undefined ? null : { label: text, target, end };
}

/** `(docs/guide.md "Its title")` points at the file, not at the file plus a
 * quoted title. An angle-bracketed destination is unwrapped the same way. */
function destinationOf(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.startsWith("<") && trimmed.endsWith(">")) return trimmed.slice(1, -1);
  const gap = trimmed.search(/\s/);
  return gap < 0 ? trimmed : trimmed.slice(0, gap);
}

function isRemoteTarget(target: string): boolean {
  const lower = target.trim().toLowerCase();
  // `javascript:` and `vbscript:` are here for the same reason `data:` is: a
  // target that is a script rather than a place is never a local file, so it is
  // shown as inert text instead of becoming something the reader can click.
  // Nothing is reachable through it either way - the href is always `#` and the
  // reader resolves the path against the project - but a script URL has no
  // business sitting in an attribute of a clickable element.
  return lower.startsWith("http://")
    || lower.startsWith("https://")
    || lower.startsWith("//")
    || lower.startsWith("data:")
    || lower.startsWith("javascript:")
    || lower.startsWith("vbscript:");
}

export function escapeHtml(input: string): string {
  return input
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function escapeAttr(input: string): string {
  return escapeHtml(input).replaceAll("`", "&#96;");
}
