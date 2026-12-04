// The three-way apply behind "Apply my changes on top of the restored
// version": the person's line edits are made in the restored text only when
// none meets a region the put back changed; otherwise nothing is applied.
import { describe, expect, it } from "vitest";

import { viewerConflictWhere, viewerLineHunks, viewerSplitLines, viewerThreeWayApply } from "../standalone/viewerThreeWay";

/** Rebuild `b` from `a` and the hunks: every hunk must be exact. */
function replay(a: string[], b: string[]): string[] {
  const hunks = viewerLineHunks(a, b)!;
  const out: string[] = [];
  let at = 0;
  for (const hunk of hunks) {
    out.push(...a.slice(at, hunk.aStart), ...b.slice(hunk.bStart, hunk.bEnd));
    at = hunk.aEnd;
  }
  out.push(...a.slice(at));
  return out;
}

describe("line differences", () => {
  it("keeps each line's own ending", () => {
    expect(viewerSplitLines("a\r\nb\nc")).toEqual(["a\r\n", "b\n", "c"]);
    expect(viewerSplitLines("")).toEqual([]);
  });

  it("finds maximal changed regions that rebuild the new text exactly", () => {
    expect(viewerLineHunks(["a", "b", "c"], ["a", "x", "c"])).toEqual([{ aStart: 1, aEnd: 2, bStart: 1, bEnd: 2 }]);
    expect(viewerLineHunks(["a", "b"], ["a", "b"])).toEqual([]);
    // Deterministic pseudo-random texts over a small alphabet.
    let seed = 7;
    const next = () => (seed = (seed * 1103515245 + 12345) % 2147483648) % 5;
    for (let round = 0; round < 200; round += 1) {
      const a = Array.from({ length: next() * 3 }, () => `l${next()}`);
      const b = Array.from({ length: next() * 3 }, () => `l${next()}`);
      expect(replay(a, b)).toEqual(b);
    }
  });
});

describe("three-way apply", () => {
  const base = "one\ntwo\nthree\nfour\nfive\n";

  it("non-overlapping edits apply cleanly on top of the restored text", () => {
    const mine = "one\ntwo\nthree, edited\nfour\nfive\nsix\n";
    const theirs = "ONE\ntwo\nthree\nfour\nfive\n";
    expect(viewerThreeWayApply(base, mine, theirs)).toEqual({ status: "merged", text: "ONE\ntwo\nthree, edited\nfour\nfive\nsix\n" });
    // Line endings come with the lines (CRLF text stays CRLF).
    const crlf = (text: string) => text.replace(/\n/g, "\r\n");
    expect(viewerThreeWayApply(crlf(base), crlf(mine), crlf(theirs))).toEqual({ status: "merged", text: crlf("ONE\ntwo\nthree, edited\nfour\nfive\nsix\n") });
  });

  it("an edit the put back made identically is already there", () => {
    const both = "one\ntwo\n3\nfour\nfive\n";
    expect(viewerThreeWayApply(base, both, both)).toEqual({ status: "merged", text: both });
  });

  it("overlapping or touching edits are refused, naming the lines of the person's text", () => {
    const theirs = "one\nTWO\nthree\nfour\nfive\n";
    expect(viewerThreeWayApply(base, "one\n2\nthree\nfour\nfive\n", theirs)).toEqual({ status: "conflict", lines: [{ from: 2, to: 2 }] });
    // Touching: a line added right after the restored change.
    expect(viewerThreeWayApply(base, "one\ntwo\nnew\nthree\nfour\nfive\n", theirs)).toEqual({ status: "conflict", lines: [{ from: 3, to: 3 }] });
    // A deletion meeting the change: "around" where the lines were.
    const removed = viewerThreeWayApply(base, "one\nthree\nfour\nfive\n", theirs);
    expect(removed).toEqual({ status: "conflict", lines: [{ from: 2, to: 1 }] });
    expect(viewerConflictWhere((removed as { lines: { from: number; to: number }[] }).lines)).toBe("around line 2");
  });

  it("no edits: the restored text as it is", () => {
    expect(viewerThreeWayApply(base, base, "x\n")).toEqual({ status: "merged", text: "x\n" });
  });

  describe("line endings", () => {
    const crlf = (text: string) => text.replace(/\n/g, "\r\n");

    it("a lone CR ends a line, as it does in the editor", () => {
      expect(viewerSplitLines("a\rb\r\nc\n")).toEqual(["a\r", "b\r\n", "c\n"]);
    });

    it("LF text typed in the editor applies cleanly onto a CRLF file, written back in CRLF", () => {
      // The textarea hands back LF; the text typed over and the restored file are CRLF.
      const mine = "one\ntwo\nthree, edited\nfour\nfive\nsix\n";
      const theirs = crlf("ONE\ntwo\nthree\nfour\nfive\n");
      expect(viewerThreeWayApply(crlf(base), mine, theirs)).toEqual({
        status: "merged",
        text: crlf("ONE\ntwo\nthree, edited\nfour\nfive\nsix\n")
      });
      // The same with an LF baseline and a CRLF restored file.
      expect(viewerThreeWayApply(base, mine, theirs)).toEqual({
        status: "merged",
        text: crlf("ONE\ntwo\nthree, edited\nfour\nfive\nsix\n")
      });
      // A CRLF draft onto an LF restored file: LF, as a save of that file writes.
      expect(viewerThreeWayApply(crlf(base), crlf(mine), "ONE\ntwo\nthree\nfour\nfive\n")).toEqual({
        status: "merged",
        text: "ONE\ntwo\nthree, edited\nfour\nfive\nsix\n"
      });
    });

    it("only line endings differ: nothing to apply, the restored text as it is", () => {
      const theirs = crlf("ONE\ntwo\nthree\nfour\nfive\n");
      expect(viewerThreeWayApply(crlf(base), base, theirs)).toEqual({ status: "merged", text: theirs });
    });

    it("a real overlap still conflicts whatever the line endings", () => {
      expect(viewerThreeWayApply(crlf(base), "one\n2\nthree\nfour\nfive\n", crlf("one\nTWO\nthree\nfour\nfive\n")))
        .toEqual({ status: "conflict", lines: [{ from: 2, to: 2 }] });
    });

    it("a mixed file keeps each restored line's own ending; the person's lines come as typed", () => {
      const mixedBase = "one\r\ntwo\nthree\r\nfour\nfive\r\n";
      const theirs = "ONE\r\ntwo\nthree\r\nfour\nfive\r\n";
      // Typed in the editor: all LF.
      const mine = "one\ntwo\nthree\nfour, edited\nfive\n";
      expect(viewerThreeWayApply(mixedBase, mine, theirs)).toEqual({
        status: "merged",
        text: "ONE\r\ntwo\nthree\r\nfour, edited\nfive\r\n"
      });
    });

    it("a missing final line ending is still an edit", () => {
      const theirs = crlf("ONE\ntwo\nthree\nfour\nfive\n");
      expect(viewerThreeWayApply(crlf(base), "one\ntwo\nthree\nfour\nfive", theirs)).toEqual({
        status: "merged",
        text: "ONE\r\ntwo\r\nthree\r\nfour\r\nfive"
      });
    });
  });

  it("says which lines conflict in words", () => {
    expect(viewerConflictWhere([{ from: 4, to: 6 }])).toBe("lines 4–6");
    expect(viewerConflictWhere([{ from: 1, to: 1 }, { from: 9, to: 9 }])).toBe("line 1 and line 9");
    expect(viewerConflictWhere([{ from: 1, to: 1 }, { from: 3, to: 3 }, { from: 5, to: 5 }, { from: 7, to: 7 }])).toBe("line 1, line 3, line 5 and 1 more place");
    expect(viewerConflictWhere([])).toContain("too much");
  });
});
