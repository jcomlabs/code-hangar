import { describe, expect, it } from "vitest";
import { applyValueStringInput, normalizeValueInput, type ValueInputSnapshot } from "../views/project-center/valueStringInput";

const mixed = "same\r\nsame\nsame\rend";

function snapshot(draft: string, start: number, end: number, inputType = "insertText", data: string | null = null): ValueInputSnapshot {
  return { draft, domValue: normalizeValueInput(draft), start, end, inputType, data, composing: false };
}

function accepted(draft: string, result: string, before: ValueInputSnapshot, expected: string) {
  expect(applyValueStringInput(draft, mixed, result, before)).toEqual({ accepted: true, text: expected });
}

describe("selection-proven semantic string edits", () => {
  it("maps UTF-16 selections past CRLF and Unicode without replacing any unselected separator", () => {
    const draft = "ação😀\r\n日本語\nlast\r";
    accepted(draft, "ação😀\n編集\nlast\n", snapshot(draft, 7, 10, "insertText", "編集"), "ação😀\r\n編集\nlast\r");
  });

  it("uses the selected occurrence among repeated lines, not an ambiguous text diff", () => {
    accepted(mixed, "same\nEDIT\nsame\nend", snapshot(mixed, 5, 9, "insertText", "EDIT"), "same\r\nEDIT\nsame\rend");
    accepted(mixed, "same\nsame\nend", snapshot(mixed, 0, 5, "deleteByCut"), "same\nsame\rend");
    accepted(mixed, "same\nsame\nend", snapshot(mixed, 5, 10, "deleteByCut"), "same\r\nsame\rend");
  });

  it("deletes one CRLF as one visible character when backspacing after it", () => {
    accepted(mixed, "samesame\nsame\nend", snapshot(mixed, 5, 5, "deleteContentBackward"), "samesame\nsame\rend");
  });

  it("does not commit the first half of an unverified compound drag move", () => {
    const draft = "A\r\nB\nC";
    // A move can remove the selection before an insertFromDrop whose payload is
    // unavailable. Reject the deletion; committing it would lose the moved text
    // even when the later refused insertion correctly preserves its own input.
    expect(applyValueStringInput(draft, draft, "B\nC", snapshot(draft, 0, 2, "deleteByDrag"))).toMatchObject({ accepted: false, text: draft });
  });

  it("deletes the selected later LF, not the first equal-looking CRLF, going forward", () => {
    accepted(mixed, "same\nsamesame\nend", snapshot(mixed, 9, 9, "deleteContentForward"), "same\r\nsamesame\rend");
  });

  it("inserts Enter as LF while keeping all prior mixed separators", () => {
    accepted(mixed, "same\n\nsame\nsame\nend", snapshot(mixed, 5, 5, "insertLineBreak"), "same\r\n\nsame\nsame\rend");
  });

  it.each(["insertFromPaste", "insertFromDrop"])("preserves CRLF/CR from %s payload only after exact DOM validation", (inputType) => {
    const payload = "new\r\nlines\rfinish";
    const result = "same\nnew\nlines\nfinish\nsame\nend";
    accepted(mixed, result, snapshot(mixed, 5, 9, inputType, payload), "same\r\nnew\r\nlines\rfinish\nsame\rend");
    expect(applyValueStringInput(mixed, mixed, result, snapshot(mixed, 5, 9, inputType, "different"))).toMatchObject({ accepted: false, text: mixed });
    expect(applyValueStringInput(mixed, mixed, result, snapshot(mixed, 5, 9, inputType))).toMatchObject({ accepted: false, text: mixed });
  });

  it("preserves the exact current draft, not the older baseline, on missing or stale beforeinput", () => {
    const draft = "changed\r\nsame\nsame\rend";
    for (const before of [null, snapshot(mixed, 0, 4), { ...snapshot(draft, 0, 7), domValue: "stale" }]) {
      expect(applyValueStringInput(draft, mixed, "replacement", before)).toMatchObject({ accepted: false, text: draft, message: expect.stringContaining("your text stays as it was") });
    }
    expect(applyValueStringInput(draft, mixed, normalizeValueInput(draft), null)).toEqual({ accepted: true, text: draft });
  });

  it("rejects edits outside the captured selection instead of widening the range", () => {
    expect(applyValueStringInput(mixed, mixed, "changed\nEDIT\nsame\nend", snapshot(mixed, 5, 9, "insertText", "EDIT"))).toMatchObject({ accepted: false, text: mixed });
    expect(applyValueStringInput(mixed, mixed, "same\nsame\nend", snapshot(mixed, 1, 1, "deleteContentBackward"))).toMatchObject({ accepted: false, text: mixed });
  });

  it.each(["historyUndo", "historyRedo", "insertCompositionText", "insertFromComposition", "formatBold", "deleteEntireSoftLine"])("refuses %s without an unambiguous replacement proof", (inputType) => {
    expect(applyValueStringInput(mixed, mixed, "changed\nsame\nsame\nend", snapshot(mixed, 0, 4, inputType, "changed"))).toMatchObject({ accepted: false, text: mixed });
  });

  it("does not infer a range for an active composition or malformed offsets", () => {
    const before = snapshot(mixed, 0, 4, "insertText", "changed");
    for (const change of [{ composing: true }, { start: -1 }, { start: 0.5 }, { end: 1000 }, { start: 8, end: 4 }]) {
      expect(applyValueStringInput(mixed, mixed, "changed\nsame\nsame\nend", { ...before, ...change })).toMatchObject({ accepted: false, text: mixed });
    }
  });

  it("replaces an explicit whole selection, and later still edits relative to that exact draft", () => {
    const replacement = "A\r\nB\rC";
    accepted(mixed, "A\nB\nC", snapshot(mixed, 0, normalizeValueInput(mixed).length, "insertFromPaste", replacement), replacement);
    accepted(replacement, "A\nnew\nC", snapshot(replacement, 2, 3, "insertText", "new"), "A\r\nnew\rC");
  });
});
