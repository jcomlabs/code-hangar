// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { searchTerms, SESSION_MATCH_WINDOW_MAX_BYTES, sessionBytesForMatch, sessionFromSearchHit, sessionReloadForMatch, textHasEvery } from "../documentSearch";
import { deepSearchHitToDocumentHit } from "../liveSearchResults";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;

describe("a conversation found by Search inside files opens at the words", () => {
  it("reads the words as the deep search does", () => {
    expect(searchTerms("  Recycle   BIN ")).toEqual(["recycle", "bin"]);
    expect(searchTerms('"recycle bin"')).toEqual(["recycle bin"]);
    expect(searchTerms('""')).toEqual([]);
    expect(textHasEvery("Where is the Recycle Bin?", ["recycle", "bin"])).toBe(true);
    expect(textHasEvery("Recycle it", ["recycle", "bin"])).toBe(false);
    expect(textHasEvery("anything", [])).toBe(false);
  });

  it("loads up to the match plus a margin, in 256 KB steps", () => {
    const step = 256 * 1024;
    expect(sessionBytesForMatch(0)).toBe(step);
    expect(sessionBytesForMatch(1)).toBe(2 * step);
    expect(sessionBytesForMatch(400 * 1024 * 1024) % step).toBe(0);
    expect(sessionBytesForMatch(400 * 1024 * 1024)).toBeGreaterThan(400 * 1024 * 1024);
  });

  it("opens loaded up to the words, with the conversation's own find on them", () => {
    // Live walk 19 Nov: a 425 MB conversation opened at its start, far from the words.
    const app = read("../App.tsx");
    expect(app).toContain("const find = { path: session.path, words: documentQuery, matchBytes: hit.matchBytes ?? null };");
    expect(app).toContain("sessionBytesForMatch(find.matchBytes)");
    expect(app).toContain("findWords={sessionFind?.path === previewSession.path ? sessionFind.words : null}");
    const view = read("../views/SessionCenterView.tsx");
    expect(view).toContain('aria-label="Find in this conversation"');
    expect(view).toContain('stepFind(event.shiftKey ? -1 : 1)');
    expect(view).toContain('" find-hit"');
    expect(view).toContain('"Not in the part loaded yet"');
    expect(view).toContain("Loading the conversation up to the words…");
  });
});

describe("a found conversation opens where the words are, in the reader", () => {
  const MB = 1024 * 1024;
  const step = 256 * 1024;

  it("loads back from the newest part to the words when the conversation is read from its end", () => {
    // A 6 MB .jsonl opens on its newest 256 KB; the words are 40 KB in (the opening request).
    const opened = { sizeBytes: 6 * MB, previewLimitBytes: step, truncated: true };
    const need = sessionReloadForMatch(opened, "newest", 40 * 1024);
    expect(need).toBe(6 * MB);
    // Words in the middle: everything from them to the end, plus a margin, in 256 KB steps.
    const middle = sessionReloadForMatch(opened, "newest", 3 * MB) as number;
    expect(middle).toBeGreaterThanOrEqual(3 * MB + step);
    expect(middle % step).toBe(0);
    expect(middle).toBeLessThan(6 * MB);
    // Words already inside the newest part: nothing more to load.
    expect(sessionReloadForMatch(opened, "newest", 6 * MB - 10)).toBeNull();
    // Too far back for one window: the reader's Load everything is used instead.
    expect(sessionReloadForMatch({ sizeBytes: 400 * MB, previewLimitBytes: step, truncated: true }, "newest", 1024)).toBe("full");
    expect(SESSION_MATCH_WINDOW_MAX_BYTES).toBe(32 * MB);
  });

  it("asks for nothing more when there is no match offset, nothing is cut, or the store is read from its start", () => {
    const opened = { sizeBytes: 6 * MB, previewLimitBytes: step, truncated: true };
    expect(sessionReloadForMatch(opened, "newest", null)).toBeNull();
    expect(sessionReloadForMatch({ ...opened, truncated: false }, "newest", 10)).toBeNull();
    // A store read from its start already loaded up to the words (sessionBytesForMatch).
    expect(sessionReloadForMatch(opened, "first", 10)).toBeNull();
  });

  it("opens a found conversation the sidebar doesn't list in the reader, not in File Explorer", () => {
    // The shape deepSearchHitToDocumentHit gives a conversation hit: a negative row number,
    // the AI app's name as its path, and the conversation file in sessionPath.
    const hit = deepSearchHitToDocumentHit({ id: 3, kind: "conversation", title: "Fix the Recycle Bin", path: "Claude Code", snippet: "…bin…", sessionPath: "C:/Users/me/.claude/projects/x/abc.jsonl", matchBytes: 120 } as never, "deep-1");
    expect(hit.nodeId).toBe(-3);
    const session = sessionFromSearchHit(hit);
    expect(session).toMatchObject({ path: "C:/Users/me/.claude/projects/x/abc.jsonl", displayName: "Fix the Recycle Bin", sourceLabel: "Claude Code", association: "loose_session", linkedRegisteredProjectIds: [] });
    // Anything that is not a conversation still goes the other ways.
    expect(sessionFromSearchHit({ ...hit, kind: "database" })).toBeNull();
    expect(sessionFromSearchHit({ ...hit, sessionPath: undefined })).toBeNull();
    const app = read("../App.tsx");
    expect(app).toContain("sessionInventory.find((candidate) => candidate.path === hit.sessionPath) ?? sessionFromSearchHit(hit)");
    // A .jsonl opens as usual first, then loads back to the words once.
    expect(app).toContain('sessionPartShown(previewSession.path) === "first"');
    expect(app).toContain("sessionReloadForMatch(sessionPreview, sessionPartShown(previewSession.path), find.matchBytes)");
  });
});
