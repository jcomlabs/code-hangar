import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { findReaderMatches, paintReaderHighlights, readerFindShortcut, readerMatchIndex, readerMatchRanges, readerTextSnapshot, revealReaderMatch, READER_FIND_MATCH_LIMIT } from "../views/project-center/readerFindModel";

function snapshotFixture(parts: Array<{ text: string; block: string; hidden?: boolean }>, limit?: number) {
  const blocks = new Map(parts.map((part) => [part.block, {}]));
  const createdRanges: Array<{ setStart: ReturnType<typeof vi.fn>; setEnd: ReturnType<typeof vi.fn> }> = [];
  const doc = {
    createRange: () => {
      const range = { setStart: vi.fn(), setEnd: vi.fn() };
      createdRanges.push(range);
      return range;
    },
    createTreeWalker: () => {
      let index = 0;
      return { nextNode: () => nodes[index++] ?? null };
    }
  };
  const nodes = parts.map((part) => ({
    data: part.text,
    parentElement: { closest: (selector: string) => selector.startsWith("[") ? part.hidden ? {} : null : blocks.get(part.block) },
    ownerDocument: doc
  }));
  const root = { ownerDocument: doc } as unknown as HTMLElement;
  return { snapshot: readerTextSnapshot(root, limit), nodes, createdRanges };
}

describe("in-document reader search", () => {
  it("turns the hidden workspace Find off while the Viewer is shown, so Ctrl+F reaches the Viewer's own Find", () => {
    const center = readFileSync(new URL("../views/ProjectCenterView.tsx", import.meta.url), "utf8") as string;
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(center).toContain("<ReaderFind ref={readerFindRef} surfaceRef={previewSurfaceRef} enabled={readerFindEnabled && !hiddenBehindViewer}");
    expect(app).toContain("hiddenBehindViewer={standalone.session !== null}");
    // The workspace is hidden (display: none) under exactly the same condition.
    expect(app).toContain('style={standalone.session ? { ...workspaceStyle, display: "none" } : workspaceStyle}');
  });

  it("keeps the keyboard reader in the Tab order when Find closes without a surviving opener", () => {
    const source = readFileSync(new URL("../views/project-center/ReaderFind.tsx", import.meta.url), "utf8") as string;
    expect(source).toContain('if (!surfaceRef.current.hasAttribute("tabindex")) surfaceRef.current.tabIndex = -1;');
    expect(source).toContain("surfaceRef.current.focus({ preventScroll: true })");
  });
  it("keeps Find, outline and Source instructions reachable when a wide source scrolls horizontally", () => {
    const css = readFileSync(new URL("../views/project-center/markdown-reader.css", import.meta.url), "utf8") as string;
    for (const selector of [".reader-find", ".markdown-reader-outline", ".source-reading-note"]) {
      const rule = css.slice(css.indexOf(`${selector} {`)).split("}")[0];
      expect(rule, selector).toContain("position: sticky");
      expect(rule, selector).toContain("left: 0");
      expect(rule, selector).toContain("max-width: 100%");
    }
  });
  it("keeps Find and On this page flush with the top of the reader, with headings landing below them", () => {
    const css = readFileSync(new URL("../views/project-center/markdown-reader.css", import.meta.url), "utf8") as string;
    const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
    // Sticky offsets start inside the reader's top padding, so top: 0 left a see-through gap.
    for (const selector of [".reader-find", ".markdown-reader-outline"]) {
      const rule = css.slice(css.indexOf(`${selector} {`)).split("}")[0];
      expect(rule, selector).toContain("top: calc(-1 * var(--reader-padding-top, 0px));");
      expect(rule, selector).toContain("background: var(--surface);");
    }
    expect(css).toContain(".reader-find + .markdown-reader-outline {\n  top: calc(60px - var(--reader-padding-top, 0px));");
    // The padding the bars cancel is the reader's own padding, in both layouts.
    expect(styles).toMatch(/\.preview-surface \{\n[^}]*--reader-padding-top: 28px;[^}]*padding: var\(--reader-padding-top\) 34px 48px;/);
    expect(styles).toMatch(/\.preview-surface \{\n\s*--reader-padding-top: 22px;[^}]*padding: 22px;/);
    // A heading you jump to clears the bar, and clears Find plus the bar when Find is open.
    expect(css).toMatch(/\.markdown-preview \[id\] \{\n  scroll-margin-top: 64px;/);
    expect(css).toMatch(/\.reader-find ~ \.markdown-preview \[id\] \{\n  scroll-margin-top: 120px;/);
  });
  it("fits rendered code to its column, scrolling sideways inside its own box", () => {
    const css = readFileSync(new URL("../views/project-center/markdown-reader.css", import.meta.url), "utf8") as string;
    const rule = css.slice(css.indexOf(".preview-surface .source-preview.readable-preview {")).split("}")[0];
    expect(rule).toContain("width: auto;");
    expect(rule).toContain("min-width: 0;");
    expect(rule).toContain("max-width: 100%;");
    expect(rule).toContain("overflow-x: auto;");
  });
  it("searches literal punctuation and preserves source offsets under Unicode case folding", () => {
    expect(findReaderMatches("a+b aaab [x](foo)", "a+b").matches).toEqual([{ start: 0, end: 3 }]);
    expect(findReaderMatches("a+b aaab [x](foo)", "[x](foo)").matches).toEqual([{ start: 9, end: 17 }]);
    expect(findReaderMatches("İx X", "x").matches).toEqual([{ start: 1, end: 2 }, { start: 3, end: 4 }]);
    expect(findReaderMatches("İx X", "x", true).matches).toEqual([{ start: 1, end: 2 }]);
    expect(findReaderMatches("Hello\n  world", "hello world").matches).toEqual([{ start: 0, end: 13 }]);
    expect(findReaderMatches(" ".repeat(200_000), " absent ").matches).toEqual([]);
    expect(findReaderMatches("Hello world", " world ").matches).toEqual([{ start: 6, end: 11 }]);
  });

  it("reports empty/no-match results and bounded match overflow honestly", () => {
    expect(findReaderMatches("Hello", " ")).toEqual({ matches: [], limited: false });
    expect(findReaderMatches("Hello", "absent")).toEqual({ matches: [], limited: false });
    const result = findReaderMatches("x ".repeat(READER_FIND_MATCH_LIMIT + 1), "x");
    expect(result.matches).toHaveLength(READER_FIND_MATCH_LIMIT);
    expect(result.limited).toBe(true);
    expect(findReaderMatches("x x", "x", false, 2).limited).toBe(false);
  });

  it("joins inline syntax spans, separates blocks and excludes hidden controls", () => {
    const { snapshot } = snapshotFixture([
      { text: "Hel", block: "p1" }, { text: "lo", block: "p1" },
      { text: "secret", block: "hidden", hidden: true }, { text: "world", block: "p2" }
    ]);
    expect(snapshot.text).toBe("Hello\nworld");
    expect(snapshot.segments.map((segment) => [segment.start, segment.length])).toEqual([[0, 3], [3, 2], [6, 5]]);
    expect(findReaderMatches(snapshot.text, "hello world").matches).toEqual([{ start: 0, end: 11 }]);
  });

  it("bounds text collection without asking for or reading more content", () => {
    const { snapshot } = snapshotFixture([{ text: "123456789", block: "p" }], 5);
    expect(snapshot.text).toBe("12345");
    expect(snapshot.segments[0].length).toBe(5);
    expect(snapshot.limited).toBe(true);
    expect(snapshotFixture([{ text: "12345", block: "p" }], 5).snapshot.limited).toBe(false);
  });

  it("maps a cross-formatting match to exact DOM range endpoints without rewriting text", () => {
    const fixture = snapshotFixture([{ text: "Hel", block: "p" }, { text: "lo", block: "p" }, { text: "world", block: "p2" }]);
    const ranges = readerMatchRanges(fixture.snapshot, findReaderMatches(fixture.snapshot.text, "hello world").matches);
    expect(ranges).toHaveLength(1);
    expect(fixture.createdRanges[0].setStart).toHaveBeenCalledWith(fixture.nodes[0], 0);
    expect(fixture.createdRanges[0].setEnd).toHaveBeenCalledWith(fixture.nodes[2], 5);
    expect(fixture.nodes.map((node) => node.data)).toEqual(["Hel", "lo", "world"]);
  });

  it("wraps next/previous match navigation without invalid empty results", () => {
    expect(readerMatchIndex(0, 3, 1)).toBe(1);
    expect(readerMatchIndex(2, 3, 1)).toBe(0);
    expect(readerMatchIndex(0, 3, -1)).toBe(2);
    expect(readerMatchIndex(0, 0, 1)).toBe(-1);
  });

  it("excludes line-number decorations while finding across exact original Source lines", () => {
    const { snapshot } = snapshotFixture([
      { text: "1234", block: "gutter", hidden: true },
      { text: "const first = 1;\r\n", block: "source" },
      { text: "// second line", block: "source" }
    ]);
    expect(snapshot.text).toBe("const first = 1;\r\n// second line");
    expect(findReaderMatches(snapshot.text, "1234").matches).toHaveLength(0);
    expect(findReaderMatches(snapshot.text, "1; // second").matches).toHaveLength(1);
  });

  it("reveals a long Source match through the outer horizontal scroller without hiding it under its gutter", () => {
    const surface = {
      scrollTop: 0, scrollLeft: 0, clientHeight: 500, clientWidth: 600, scrollWidth: 2000,
      getBoundingClientRect: () => ({ top: 100, left: 50 }),
      querySelectorAll: () => [],
      querySelector: () => ({ getBoundingClientRect: () => ({ width: 50 }) })
    };
    const content = { scrollWidth: 1800, clientWidth: 1800, scrollLeft: 0 };
    const range = { getBoundingClientRect: () => ({ top: 800, left: 1400, right: 1470 }) };
    revealReaderMatch(range as Range, surface as unknown as HTMLElement, content as unknown as HTMLElement);
    expect(surface.scrollLeft).toBeCloseTo(1102.7);
    expect(content.scrollLeft).toBe(0);
  });

  it("owns Ctrl+F/F3/Escape only for the active reader and yields to modal dialogs", () => {
    const key = { key: "f", ctrlKey: true, metaKey: false, shiftKey: false, altKey: false, defaultPrevented: false };
    expect(readerFindShortcut(key, true, false, false)).toBe("open");
    expect(readerFindShortcut(key, false, false, false)).toBeNull();
    expect(readerFindShortcut(key, true, false, true)).toBeNull();
    expect(readerFindShortcut({ ...key, defaultPrevented: true }, true, false, false)).toBeNull();
    expect(readerFindShortcut({ ...key, ctrlKey: false, key: "F3" }, true, true, false)).toBe("next");
    expect(readerFindShortcut({ ...key, ctrlKey: false, key: "F3", shiftKey: true }, true, true, false)).toBe("previous");
    expect(readerFindShortcut({ ...key, ctrlKey: false, key: "Escape" }, true, true, false)).toBe("close");
    expect(readerFindShortcut({ ...key, ctrlKey: false, key: "Escape" }, true, false, false)).toBeNull();
  });

  it("cleans both CSS highlight layers and gives the active match priority", () => {
    const registry = new Map<string, unknown>();
    class Highlight {
      priority = 0;
      ranges: Range[];
      constructor(...ranges: Range[]) { this.ranges = ranges; }
    }
    const ranges = [{}, {}] as Range[];
    const cleanup = paintReaderHighlights(ranges, 1, { CSS: { highlights: registry }, Highlight });
    expect((registry.get("codehangar-reader-matches") as Highlight).ranges).toEqual(ranges);
    expect((registry.get("codehangar-reader-current") as Highlight).ranges).toEqual([ranges[1]]);
    expect((registry.get("codehangar-reader-current") as Highlight).priority).toBe(1);
    cleanup();
    expect(registry.size).toBe(0);
  });

  it("reveals long source lines below expanded sticky reader controls", () => {
    const surface = {
      scrollTop: 40,
      clientHeight: 600,
      getBoundingClientRect: () => ({ top: 100 }),
      querySelectorAll: () => [60, 250].map((height) => ({ getBoundingClientRect: () => ({ height }) }))
    };
    const content = {
      scrollLeft: 10,
      scrollWidth: 1400,
      clientWidth: 400,
      getBoundingClientRect: () => ({ left: 200 })
    };
    const range = { getBoundingClientRect: () => ({ top: 800, left: 900 }) };
    revealReaderMatch(range as Range, surface as unknown as HTMLElement, content as unknown as HTMLElement);
    expect(surface.scrollTop).toBe(406);
    expect(content.scrollLeft).toBe(570);
  });
});
