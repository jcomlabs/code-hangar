// Applying text kept after a put back onto the restored file: a real
// three-way apply by lines. The person's edits are the line differences
// between the text they typed over (`base`) and their text (`mine`); the put
// back's are the differences between `base` and the restored text (`theirs`).
// The person's edits are applied onto the restored text only when none of
// them touches a region the put back changed; otherwise nothing is applied.
// Lines are compared without their line-ending kind (a textarea hands back
// LF for a CRLF or CR file, and the restored copy may use another kind than
// the text typed over), and the result is written in the restored file's
// line endings exactly as a normal save writes them (preserveDraftLineEndings).
// Pure, so it is tested on its own.

import { preserveDraftLineEndings } from "../fileDrafts";

/** One changed region: lines [aStart, aEnd) of the old text became lines [bStart, bEnd) of the new one. */
export interface ViewerLineHunk {
  aStart: number;
  aEnd: number;
  bStart: number;
  bEnd: number;
}

/** Beyond this many changed lines the two texts are too far apart to line up here. */
const MAX_EDIT_DISTANCE = 2000;

/**
 * The lines of a text, each with its own line ending (`\n`, `\r\n`, a lone
 * `\r`, or none for the last). A lone `\r` ends a line, as it does in the
 * editor (a textarea turns it into `\n`).
 */
export function viewerSplitLines(text: string): string[] {
  return text.match(/[^\r\n]*(?:\r\n|\r|\n)|[^\r\n]+/g) ?? [];
}

/**
 * What a line is compared by: its text, and whether it ends a line at all,
 * but not which line ending it has. `a\r\n` and `a\n` are the same line;
 * `a` (the last line, no ending) is not.
 */
function lineKey(line: string): string {
  return line.replace(/(?:\r\n|\r|\n)$/, "\n");
}

/**
 * The changed regions from `a` to `b` (Myers' shortest edit script), in
 * order, each maximal. Null when more than MAX_EDIT_DISTANCE lines change.
 */
export function viewerLineHunks(a: readonly string[], b: readonly string[]): ViewerLineHunk[] | null {
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start += 1;
  let endA = a.length;
  let endB = b.length;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA -= 1;
    endB -= 1;
  }
  const n = endA - start;
  const m = endB - start;
  if (n === 0 && m === 0) return [];
  if (n === 0 || m === 0) return [{ aStart: start, aEnd: endA, bStart: start, bEnd: endB }];
  const at = (index: number) => a[start + index];
  const bt = (index: number) => b[start + index];
  // trace[d] holds, for each diagonal k in [-(d+1), d+1], the furthest x reached with d edits.
  const trace: Int32Array[] = [];
  let previous = new Int32Array(3).fill(-1);
  previous[2] = 0; // diagonal 1, before any edit: x = 0
  let previousOffset = 1;
  let found = -1;
  for (let d = 0; d <= Math.min(n + m, MAX_EDIT_DISTANCE); d += 1) {
    const offset = d + 1;
    const current = new Int32Array(2 * d + 3).fill(-1);
    for (let k = -d; k <= d; k += 2) {
      const down = k === -d || (k !== d && previous[k - 1 + previousOffset] < previous[k + 1 + previousOffset]);
      let x = down ? previous[k + 1 + previousOffset] : previous[k - 1 + previousOffset] + 1;
      let y = x - k;
      while (x < n && y < m && at(x) === bt(y)) {
        x += 1;
        y += 1;
      }
      current[k + offset] = x;
      if (x >= n && y >= m) {
        found = d;
        break;
      }
    }
    trace.push(current);
    if (found >= 0) break;
    previous = current;
    previousOffset = offset;
  }
  if (found < 0) return null;
  // Walk back from the end, marking each line deleted from `a` or inserted into `b`.
  const deleted = new Uint8Array(n);
  const inserted = new Uint8Array(m);
  let x = n;
  let y = m;
  for (let d = found; d > 0; d -= 1) {
    const before = trace[d - 1];
    const beforeOffset = d;
    const k = x - y;
    const down = k === -d || (k !== d && before[k - 1 + beforeOffset] < before[k + 1 + beforeOffset]);
    const priorK = down ? k + 1 : k - 1;
    const priorX = before[priorK + beforeOffset];
    const priorY = priorX - priorK;
    if (down) inserted[priorY] = 1;
    else deleted[priorX] = 1;
    x = priorX;
    y = priorY;
  }
  // Group the marks into maximal regions between unchanged lines.
  const hunks: ViewerLineHunk[] = [];
  let i = 0;
  let j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && !deleted[i] && !inserted[j]) {
      i += 1;
      j += 1;
      continue;
    }
    const hunk = { aStart: start + i, aEnd: start + i, bStart: start + j, bEnd: start + j };
    while ((i < n && deleted[i]) || (j < m && inserted[j])) {
      while (i < n && deleted[i]) i += 1;
      while (j < m && inserted[j]) j += 1;
    }
    hunk.aEnd = start + i;
    hunk.bEnd = start + j;
    hunks.push(hunk);
  }
  return hunks;
}

/** Lines of the person's text (1-based, inclusive) whose edit meets a change the put back made. */
export interface ViewerConflictLines {
  from: number;
  /** Below `from` when the edit removed lines: the conflict is where they were. */
  to: number;
}

export type ViewerThreeWayResult =
  | { status: "merged"; text: string }
  /** `lines` empty: the texts are too far apart to line up at all. */
  | { status: "conflict"; lines: ViewerConflictLines[] };

function sameLines(a: readonly string[], aStart: number, aEnd: number, b: readonly string[], bStart: number, bEnd: number): boolean {
  if (aEnd - aStart !== bEnd - bStart) return false;
  for (let index = 0; index < aEnd - aStart; index += 1) if (a[aStart + index] !== b[bStart + index]) return false;
  return true;
}

/**
 * Apply the person's edits (`base` → `mine`) onto `theirs` (`base` → the
 * restored text). An edit that meets a region the put back changed (overlaps
 * it, or touches it, insertions at the same place included) is a conflict and
 * nothing at all is applied. An edit the put back made identically is already
 * there. Lines match whatever their line-ending kind (lineKey). Unchanged
 * lines are taken from `theirs` as they are, and the result is given the
 * restored file's line endings the way a normal save gives a draft its file's
 * (one kind throughout when the restored file uses one; a mixed file keeps
 * each restored line's own and the person's lines as typed).
 */
export function viewerThreeWayApply(base: string, mine: string, theirs: string): ViewerThreeWayResult {
  if (mine === base) return { status: "merged", text: theirs };
  const baseLines = viewerSplitLines(base);
  const mineLines = viewerSplitLines(mine);
  const theirLines = viewerSplitLines(theirs);
  const baseKeys = baseLines.map(lineKey);
  const mineKeys = mineLines.map(lineKey);
  const theirKeys = theirLines.map(lineKey);
  const ours = viewerLineHunks(baseKeys, mineKeys);
  const restored = viewerLineHunks(baseKeys, theirKeys);
  if (!ours || !restored) return { status: "conflict", lines: [] };
  // Only line endings differ: nothing of the person's to apply.
  if (ours.length === 0) return { status: "merged", text: theirs };
  const conflicts: ViewerConflictLines[] = [];
  const applied: Array<{ hunk: ViewerLineHunk; lines: readonly string[] }> = restored.map((hunk) => ({ hunk, lines: theirLines }));
  for (const edit of ours) {
    const same = restored.some((change) => change.aStart === edit.aStart && change.aEnd === edit.aEnd
      && sameLines(mineKeys, edit.bStart, edit.bEnd, theirKeys, change.bStart, change.bEnd));
    if (same) continue;
    const meets = restored.some((change) => edit.aStart <= change.aEnd && change.aStart <= edit.aEnd);
    if (meets) {
      conflicts.push({ from: edit.bStart + 1, to: edit.bEnd });
      continue;
    }
    applied.push({ hunk: edit, lines: mineLines });
  }
  if (conflicts.length > 0) return { status: "conflict", lines: conflicts };
  applied.sort((left, right) => left.hunk.aStart - right.hunk.aStart);
  // A base line outside every change the put back made is the same line in
  // `theirs`, shifted by what the put back's changes before it added or
  // removed: it is taken from there, with the restored file's own ending.
  const theirIndex = (baseIndex: number) => {
    let shift = 0;
    for (const change of restored) {
      if (change.aEnd > baseIndex) break;
      shift += (change.bEnd - change.bStart) - (change.aEnd - change.aStart);
    }
    return baseIndex + shift;
  };
  const out: string[] = [];
  let at = 0;
  for (const { hunk, lines } of applied) {
    for (let index = at; index < hunk.aStart; index += 1) out.push(theirLines[theirIndex(index)]);
    for (let index = hunk.bStart; index < hunk.bEnd; index += 1) out.push(lines[index]);
    at = hunk.aEnd;
  }
  for (let index = at; index < baseLines.length; index += 1) out.push(theirLines[theirIndex(index)]);
  return { status: "merged", text: preserveDraftLineEndings(out.join(""), theirs) };
}

/** Which lines of the person's text conflict, in words: "lines 4–6, line 9 and around line 12". */
export function viewerConflictWhere(lines: readonly ViewerConflictLines[]): string {
  if (lines.length === 0) return "your changes and the put back change too much of the text to line up";
  const parts = lines.slice(0, 3).map(({ from, to }) => to < from ? `around line ${from}` : to === from ? `line ${from}` : `lines ${from}–${to}`);
  const more = lines.length - parts.length;
  if (more > 0) parts.push(`${more} more ${more === 1 ? "place" : "places"}`);
  return parts.length === 1 ? parts[0] : `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}`;
}
