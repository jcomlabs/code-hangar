// What the text editor does while a draft is typed: continuing a list or a
// quote on Enter, and noticing when a mixed line-ending file changes its
// endings. Only the preview pane uses these, so they live apart from
// fileDrafts.ts (which the app shell loads at start) and ship with that view.
import { countLineEndings, lineEndingKinds, type LineEndingCounts } from "./fileDrafts";

export interface MixedLineEndingChange {
  before: LineEndingCounts;
  after: LineEndingCounts;
  resultingConvention: "CRLF" | "LF" | "CR" | "mixed" | "none";
}

/** Counts are exact byte-separator counts, not a guessed number of converted
 * lines: inserting/deleting lines makes that attribution ambiguous. */
export function mixedLineEndingChange(baseline: string, draft: string): MixedLineEndingChange | null {
  if (baseline === draft) return null;
  const before = countLineEndings(baseline);
  if (lineEndingKinds(before) < 2) return null;
  const originalEndings = baseline.matchAll(/\r\n|\r|\n/g);
  const draftEndings = draft.matchAll(/\r\n|\r|\n/g);
  let changed = false;
  for (;;) {
    const original = originalEndings.next();
    const current = draftEndings.next();
    if (original.done !== current.done || original.value?.[0] !== current.value?.[0]) { changed = true; break; }
    if (original.done) break;
  }
  if (!changed) return null;
  const after = countLineEndings(draft);
  const kinds = lineEndingKinds(after);
  const resultingConvention = kinds === 0 ? "none" : kinds > 1 ? "mixed" : after.crlf > 0 ? "CRLF" : after.cr > 0 ? "CR" : "LF";
  return { before, after, resultingConvention };
}

export interface ContinuedLine {
  text: string;
  caret: number;
}

const UNORDERED_ITEM = /^(\s*)([-+*])([ \t]+)(\[[ xX]\][ \t]+)?/;
const ORDERED_ITEM = /^(\s*)(\d{1,9})([.)])([ \t]+)/;
const QUOTE_LINE = /^(\s*>[ \t]?)+/;

/** What pressing Enter should do inside a list or a quote.
 *
 * A wrapped bullet has to be re-typed by hand in an editor that does not do
 * this, which is why every editor in this segment does. It returns null when
 * the line is ordinary, so the textarea keeps its normal behaviour; the caller
 * never has to decide.
 *
 * Pure on purpose: all of the behaviour is decided here, from a string and two
 * offsets, so it can be tested without a DOM. The offsets are the textarea's
 * own, which always uses LF regardless of the file's convention - the draft
 * store restores that convention afterwards.
 */
export function continueMarkdownLine(text: string, selectionStart: number, selectionEnd: number): ContinuedLine | null {
  const start = Math.min(selectionStart, selectionEnd);
  const end = Math.max(selectionStart, selectionEnd);
  const lineStart = text.lastIndexOf("\n", start - 1) + 1;
  const lineEndIndex = text.indexOf("\n", end);
  const lineEnd = lineEndIndex < 0 ? text.length : lineEndIndex;
  const line = text.slice(lineStart, lineEnd);

  const unordered = UNORDERED_ITEM.exec(line);
  const ordered = unordered ? null : ORDERED_ITEM.exec(line);
  const quote = unordered || ordered ? null : QUOTE_LINE.exec(line);
  const match = unordered ?? ordered ?? quote;
  if (!match) return null;

  const marker = match[0];
  // An item with nothing in it is the author saying the list is finished. The
  // marker goes rather than repeating forever, which is what Enter means there.
  if (line.slice(marker.length).trim().length === 0 && start >= lineStart + marker.length) {
    return { text: `${text.slice(0, lineStart)}${text.slice(lineEnd)}`, caret: lineStart };
  }

  let next: string;
  if (unordered) {
    // A carried-over task box starts unticked: the new item is not done.
    const task = unordered[4] ? "[ ] " : "";
    next = `${unordered[1]}${unordered[2]}${unordered[3]}${task}`;
  } else if (ordered) {
    next = `${ordered[1]}${Math.min(Number(ordered[2]) + 1, 999999999)}${ordered[3]}${ordered[4]}`;
  } else {
    next = marker;
  }

  const inserted = `\n${next}`;
  return {
    text: `${text.slice(0, start)}${inserted}${text.slice(end)}`,
    caret: start + inserted.length
  };
}
