import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { continueMarkdownLine } from "../draftEditing";

/** Press Enter with the caret marked by `|`, and read back the same notation. */
function enter(notation: string): string | null {
  const caret = notation.indexOf("|");
  const selectionEnd = notation.indexOf("|", caret + 1);
  const text = notation.replaceAll("|", "");
  const start = caret;
  const end = selectionEnd < 0 ? caret : selectionEnd - 1;
  const result = continueMarkdownLine(text, start, end);
  if (!result) return null;
  return `${result.text.slice(0, result.caret)}|${result.text.slice(result.caret)}`;
}

describe("Enter inside a list or a quote", () => {
  it("carries the bullet to the next line", () => {
    expect(enter("- first|")).toBe("- first\n- |");
    expect(enter("* first|")).toBe("* first\n* |");
    expect(enter("+ first|")).toBe("+ first\n+ |");
  });

  it("keeps the indentation, so a nested list stays nested", () => {
    expect(enter("- outer\n  - inner|")).toBe("- outer\n  - inner\n  - |");
    expect(enter("    - deep|")).toBe("    - deep\n    - |");
  });

  it("counts an ordered list on", () => {
    expect(enter("1. first|")).toBe("1. first\n2. |");
    expect(enter("9. ninth|")).toBe("9. ninth\n10. |");
    expect(enter("3) third|")).toBe("3) third\n4) |");
  });

  it("carries a task box over unticked, because the new item is not done", () => {
    expect(enter("- [x] done|")).toBe("- [x] done\n- [ ] |");
    expect(enter("- [ ] pending|")).toBe("- [ ] pending\n- [ ] |");
  });

  it("carries a quote", () => {
    expect(enter("> quoted|")).toBe("> quoted\n> |");
    expect(enter("> > nested|")).toBe("> > nested\n> > |");
  });

  it("ends the list when the author presses Enter on an empty item", () => {
    expect(enter("- first\n- |")).toBe("- first\n|");
    expect(enter("1. first\n2. |")).toBe("1. first\n|");
    expect(enter("  - nested\n  - |")).toBe("  - nested\n|");
    expect(enter("> quoted\n> |")).toBe("> quoted\n|");
  });

  it("splits an item and carries the marker, keeping the rest of the line", () => {
    expect(enter("- first| and second")).toBe("- first\n- | and second");
  });

  it("does not end the list when the caret is before the item's text", () => {
    // The marker must not be eaten just because nothing precedes the caret; the
    // item still has content and the author is splitting at its start.
    expect(enter("- |first")).toBe("- \n- |first");
  });

  it("replaces a selection and then carries the marker", () => {
    expect(enter("- keep|drop|")).toBe("- keep\n- |");
  });

  it("leaves an ordinary line alone, so Enter keeps its normal behaviour", () => {
    expect(enter("just a paragraph|")).toBeNull();
    expect(enter("# A heading|")).toBeNull();
    expect(enter("|")).toBeNull();
    expect(enter("    indented code|")).toBeNull();
    // A marker needs its space: `-first` is a word, not a bullet.
    expect(enter("-first|")).toBeNull();
    // A thematic break is not a list item.
    expect(enter("---|")).toBeNull();
  });

  it("does not run away on a number no list could have", () => {
    expect(enter("999999999. last|")).toBe("999999999. last\n999999999. |");
  });
});

// The logic above is pure and fully covered. What a unit test cannot see is
// whether it is still connected, and whether the two guards that keep it out of
// the way are still there. A handler that fires during IME composition would
// break every CJK line, which is the shape this editor is already tested for.
describe("the editor keeps the handler, and its guards, connected", () => {
  const source = readFileSync(new URL("../views/project-center/PreviewPane.tsx", import.meta.url), "utf8") as string;

  it("runs on the real draft textarea", () => {
    expect(source).toContain("onKeyDown={continueListOnEnter}");
    expect(source).toContain("continueMarkdownLine(element.value, element.selectionStart, element.selectionEnd)");
  });

  it("stays out of the way of composition, Shift and shortcuts", () => {
    expect(source).toContain("event.nativeEvent.isComposing");
    expect(source).toContain("event.shiftKey || event.ctrlKey || event.metaKey || event.altKey");
  });

  it("puts the caret back after React re-renders the draft", () => {
    expect(source).toContain("setSelectionRange(caret, caret)");
    expect(source).toContain("}, [editor.draft]);");
  });
});
