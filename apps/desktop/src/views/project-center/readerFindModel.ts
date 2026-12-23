export const READER_FIND_TEXT_LIMIT = 2_000_000;
export const READER_FIND_MATCH_LIMIT = 1_000;
export const READER_FIND_QUERY_LIMIT = 256;

export interface ReaderMatch {
  start: number;
  end: number;
}

export interface ReaderTextSegment {
  node: Text;
  start: number;
  length: number;
}

export interface ReaderTextSnapshot {
  text: string;
  segments: ReaderTextSegment[];
  limited: boolean;
}

/** Search only text already painted by the authorized reader. Block separators
 * let a phrase cross adjacent paragraphs; inline formatting stays contiguous. */
export function readerTextSnapshot(root: HTMLElement, limit = READER_FIND_TEXT_LIMIT): ReaderTextSnapshot {
  const walker = root.ownerDocument.createTreeWalker(root, 4 /* SHOW_TEXT */);
  const segments: ReaderTextSegment[] = [];
  const chunks: string[] = [];
  let length = 0;
  let previousBlock: Element | null = null;
  let limited = false;
  for (let current = walker.nextNode(); current; current = walker.nextNode()) {
    const node = current as Text;
    const parent = node.parentElement;
    if (!parent || parent.closest('[hidden], [aria-hidden="true"], script, style, button, textarea, input, select')) continue;
    const body = node.data;
    if (!body) continue;
    if (length >= limit) { limited = true; break; }
    const block = parent.closest("p, li, h1, h2, h3, h4, h5, h6, pre, td, th, blockquote");
    if (segments.length > 0 && block !== previousBlock) {
      chunks.push("\n");
      length += 1;
    }
    const text = body.slice(0, Math.max(0, limit - length));
    if (text) {
      segments.push({ node, start: length, length: text.length });
      chunks.push(text);
      length += text.length;
    }
    previousBlock = block;
    if (text.length < body.length) { limited = true; break; }
  }
  return { text: chunks.join(""), segments, limited };
}

/** Literal search: user punctuation never becomes regex syntax. Unicode case
 * folding keeps original string offsets, unlike lowercasing the whole document. */
export function findReaderMatches(text: string, query: string, caseSensitive = false, limit = READER_FIND_MATCH_LIMIT) {
  const matches: ReaderMatch[] = [];
  if (!query.trim() || limit < 1) return { matches, limited: false };
  // Trim phrase boundaries so an unanchored leading whitespace quantifier cannot
  // repeatedly backtrack over a very long blank source line.
  const literal = query.trim().slice(0, READER_FIND_QUERY_LIMIT).replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replace(/\s+/g, "\\s+");
  const expression = new RegExp(literal, caseSensitive ? "gu" : "giu");
  let limited = false;
  for (let match = expression.exec(text); match; match = expression.exec(text)) {
    if (matches.length >= limit) { limited = true; break; }
    matches.push({ start: match.index, end: match.index + match[0].length });
  }
  return { matches, limited };
}

export function readerMatchIndex(current: number, count: number, direction: 1 | -1): number {
  if (count === 0) return -1;
  return (current + direction + count) % count;
}

export function readerFindShortcut(
  event: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey: boolean; defaultPrevented: boolean },
  readerActive: boolean,
  findOpen: boolean,
  modalOpen: boolean
): "open" | "close" | "next" | "previous" | null {
  if (!readerActive || modalOpen || event.defaultPrevented || event.altKey) return null;
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") return "open";
  if (event.ctrlKey || event.metaKey || !findOpen) return null;
  if (event.key === "Escape") return "close";
  if (event.key === "F3") return event.shiftKey ? "previous" : "next";
  return null;
}

/** Map logical text offsets back to existing text nodes. Ranges highlight across
 * syntax spans/Markdown emphasis without replacing React-owned DOM or HTML. */
export function readerMatchRanges(snapshot: ReaderTextSnapshot, matches: readonly ReaderMatch[]): Range[] {
  const { segments } = snapshot;
  const ranges: Range[] = [];
  let startIndex = 0;
  for (const match of matches) {
    while (startIndex < segments.length && segments[startIndex].start + segments[startIndex].length <= match.start) startIndex += 1;
    const start = segments[startIndex];
    if (!start) break;
    let endIndex = startIndex;
    while (endIndex + 1 < segments.length && segments[endIndex + 1].start < match.end) endIndex += 1;
    const end = segments[endIndex];
    const range = start.node.ownerDocument.createRange();
    range.setStart(start.node, Math.max(0, match.start - start.start));
    range.setEnd(end.node, Math.min(end.length, match.end - end.start));
    ranges.push(range);
  }
  return ranges;
}

type HighlightRegistry = { set(name: string, highlight: unknown): void; delete(name: string): boolean };
type HighlightEnvironment = {
  Highlight?: new (...ranges: Range[]) => { priority?: number };
  CSS?: { highlights?: HighlightRegistry };
};

/** CSS highlights do not alter source DOM, links, selections or sanitization.
 * Older WebViews fall back to the active browser selection, not HTML mutation. */
export function paintReaderHighlights(ranges: readonly Range[], active: number, environment: HighlightEnvironment = globalThis as HighlightEnvironment): () => void {
  const registry = environment.CSS?.highlights;
  const Highlight = environment.Highlight;
  if (registry && Highlight) {
    registry.set("codehangar-reader-matches", new Highlight(...ranges));
    const activeHighlight = new Highlight(...(ranges[active] ? [ranges[active]] : []));
    activeHighlight.priority = 1;
    registry.set("codehangar-reader-current", activeHighlight);
    return () => {
      registry.delete("codehangar-reader-matches");
      registry.delete("codehangar-reader-current");
    };
  }
  const range = ranges[active];
  const selection = range?.startContainer.ownerDocument?.getSelection();
  if (!range || !selection) return () => undefined;
  selection.removeAllRanges();
  selection.addRange(range);
  return () => {
    if (selection.rangeCount === 1 && selection.getRangeAt(0) === range) selection.removeAllRanges();
  };
}

export function revealReaderMatch(range: Range, surface: HTMLElement, content: HTMLElement) {
  const match = range.getBoundingClientRect();
  const viewport = surface.getBoundingClientRect();
  const stickyHeight = Array.from(surface.querySelectorAll<HTMLElement>(".reader-find, .markdown-reader-outline"))
    .reduce((height, control) => height + control.getBoundingClientRect().height, 0);
  surface.scrollTop += match.top - viewport.top - Math.max(stickyHeight + 24, 100, surface.clientHeight * 0.35);
  if (content.scrollWidth > content.clientWidth) {
    const contentBounds = content.getBoundingClientRect();
    content.scrollLeft += match.left - contentBounds.left - content.clientWidth * 0.35;
  } else if (surface.scrollWidth > surface.clientWidth) {
    // Source uses its full intrinsic width; horizontal scrolling belongs to the
    // outer reader, not the pre. Leave room for the sticky line-number gutter.
    const gutterWidth = surface.querySelector<HTMLElement>(".source-line-gutter")?.getBoundingClientRect().width ?? 0;
    const visibleLeft = viewport.left + gutterWidth + 16;
    const visibleRight = viewport.left + surface.clientWidth - 16;
    if (match.left < visibleLeft || match.right > visibleRight) {
      surface.scrollLeft += match.left - visibleLeft - Math.max(0, surface.clientWidth - gutterWidth - 32) * 0.35;
    }
  }
}
