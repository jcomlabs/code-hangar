import { describe, expect, it, vi } from "vitest";
import { api } from "../api";

import {
  boundedDocumentSearchLimit,
  DOCUMENT_SEARCH_DEFAULT_RESULTS,
  DOCUMENT_SEARCH_MATCH_EXPLANATION,
  DOCUMENT_SEARCH_MAX_QUERY_CHARS,
  DOCUMENT_SEARCH_MAX_QUERY_TERMS,
  DOCUMENT_SEARCH_MAX_RESULTS,
  documentSearchCriteriaKey,
  documentSearchQueryError,
  documentSearchQueryTerms,
  prepareDocumentSearchFilters
} from "../documentSearch";
import { appendSearchHits, deepSearchEndLine, deepSearchHitToDocumentHit, followDeepSearch } from "../liveSearchResults";
import { canSubmitDocumentSearch } from "../views/DiscoverView";

describe("bounded document search contract", () => {
  it("keeps live results addressable when the file has no catalog entry", () => {
    const hit = {
      id: 7, kind: "conversation" as const, projectId: null, nodeId: null,
      title: "Conversation", path: "chat.jsonl", sessionPath: "chat.jsonl",
      snippet: "matched words", matchBytes: 420
    };
    expect(deepSearchHitToDocumentHit(hit, "job-one")).toMatchObject({
      nodeId: -7, projectId: -1, deepJobId: "job-one", deepHitId: 7,
      sessionPath: "chat.jsonl", matchBytes: 420
    });
    expect(deepSearchHitToDocumentHit({ ...hit, projectId: 3, nodeId: 15 }, "job-two"))
      .toMatchObject({ projectId: 3, nodeId: 15, deepJobId: "job-two" });
  });

  it("leaves a newer search alone if a previous status request completes late", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("window", { setTimeout });
    let current = true;
    const read = vi.spyOn(api, "deepSearchStatus").mockImplementation(async () => {
      current = false;
      throw new Error("previous job closed");
    });
    const listener = { isCurrent: () => current, onHits: vi.fn(), onStatus: vi.fn(), onNote: vi.fn(), onMessage: vi.fn() };
    try {
      const done = followDeepSearch("old-job", [], 5, listener);
      await vi.advanceTimersByTimeAsync(1000);
      await done;
      expect(read).toHaveBeenCalledWith("old-job", 0);
      expect(listener.onHits).not.toHaveBeenCalled();
      expect(listener.onNote).not.toHaveBeenCalled();
      expect(listener.onStatus).not.toHaveBeenCalled();
      expect(listener.onMessage).not.toHaveBeenCalled();
    } finally {
      read.mockRestore();
      vi.unstubAllGlobals();
      vi.useRealTimers();
    }
  });

  it.each([
    [undefined, DOCUMENT_SEARCH_DEFAULT_RESULTS],
    [0, DOCUMENT_SEARCH_MAX_RESULTS],
    [-1, 1],
    [25.9, 25],
    [DOCUMENT_SEARCH_MAX_RESULTS + 1, DOCUMENT_SEARCH_MAX_RESULTS],
    [Number.POSITIVE_INFINITY, DOCUMENT_SEARCH_MAX_RESULTS]
  ])("normalizes result limit %s to %s", (input, expected) => {
    expect(boundedDocumentSearchLimit(input)).toBe(expected);
  });

  it("normalizes the legacy zero sentinel before a request crosses the API boundary", () => {
    expect(prepareDocumentSearchFilters({ query: "reader performance", limit: 0 })).toEqual({
      query: "reader performance",
      limit: DOCUMENT_SEARCH_MAX_RESULTS
    });
  });

  it("counts the same whitespace-delimited searchable terms as the FTS boundary", () => {
    expect(documentSearchQueryTerms("  README!!! cloud_safe foo/bar -- ...  ")).toEqual([
      "README",
      "cloud_safe",
      "foobar",
      "--",
      "..."
    ]);
  });

  it("rejects overlong queries instead of truncating away required AND terms", () => {
    const tooManyCharacters = "x".repeat(DOCUMENT_SEARCH_MAX_QUERY_CHARS + 1);
    const tooManyTerms = Array.from(
      { length: DOCUMENT_SEARCH_MAX_QUERY_TERMS + 1 },
      (_, index) => `term${index}`
    ).join(" ");

    expect(documentSearchQueryError(tooManyCharacters)).toContain(`${DOCUMENT_SEARCH_MAX_QUERY_CHARS} characters`);
    expect(documentSearchQueryError(tooManyTerms)).toContain(`${DOCUMENT_SEARCH_MAX_QUERY_TERMS} words`);
    expect(documentSearchQueryError(tooManyTerms)).toContain("must contain all of them");
    expect(() => prepareDocumentSearchFilters({ query: tooManyTerms, limit: 10 })).toThrow(RangeError);
    expect(canSubmitDocumentSearch(tooManyTerms, false, false)).toBe(false);
  });

  it("states the AND behavior explicitly", () => {
    expect(DOCUMENT_SEARCH_MATCH_EXPLANATION).toContain("all of your words");
    expect(DOCUMENT_SEARCH_MATCH_EXPLANATION).toContain("in any order");
  });

  it("uses the effective bounded limit in stale-result criteria", () => {
    const criteria = {
      query: "README",
      scope: "all" as const,
      projectId: null,
      indexedKind: "context",
      pathFilter: "",
      nameFilter: "",
      limit: 0,
      includeFixtureProjects: false
    };

    expect(documentSearchCriteriaKey(criteria)).toBe(documentSearchCriteriaKey({
      ...criteria,
      limit: DOCUMENT_SEARCH_MAX_RESULTS
    }));
    const everything = { ...criteria, level: "everything" as const };
    expect(documentSearchCriteriaKey(everything)).not.toBe(documentSearchCriteriaKey({
      ...everything, includeGenerated: true
    }));
  });

  it("shares one result limit across docs, code and successive live batches", () => {
    const doc = { projectId: 1, nodeId: 1, title: "Readme", path: "docs/README.md", snippet: "" };
    const code = { ...doc, kind: "code" as const, nodeId: 2, path: "app.ts" };
    const db = { ...doc, kind: "database" as const, nodeId: 3, path: "data.db", deepHitId: 4 };
    const first = appendSearchHits([doc], [code], 4);
    const next = appendSearchHits(first.hits, [
      { ...doc, kind: "file", path: "docs\\README.md" }, { ...code, kind: "file" },
      db, { ...db, deepHitId: 5 },
    ], 4);
    expect(next).toEqual({ hits: [doc, code, db, { ...db, deepHitId: 5 }], truncated: false });
    expect(appendSearchHits(next.hits, [{ ...code, kind: "file" }], 4).truncated).toBe(false);
    expect(appendSearchHits(next.hits, [{ ...doc, projectId: 2 }], 4)).toEqual({ hits: next.hits, truncated: true });
    expect(first.hits).toEqual([doc, code]);
  });
});

describe("the status-bar line when a deep search ends", () => {
  it("counts what the page lists and says stopped after a Stop", () => {
    // Live walk 19 Nov: the bar said "532 more results" while the page listed 522,
    // and "finished" after a Stop.
    expect(deepSearchEndLine("done", 522, false)).toBe("Search inside files finished: 522 more results.");
    expect(deepSearchEndLine("done", 1, false)).toBe("Search inside files finished: 1 more result.");
    expect(deepSearchEndLine("done", 2000, true)).toBe("Search inside files finished: 2000+ more results.");
    expect(deepSearchEndLine("stopped", 0, false)).toBe("Search inside files stopped: 0 more results found before you stopped it.");
    expect(deepSearchEndLine("failed", 3, false)).toContain("couldn't finish");
  });
});

describe("the deep search progress row", () => {
  it("never squeezes Stop beside a long path", async () => {
    // @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
    const { readFileSync } = await import("node:fs");
    const css = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
    const rule = css.match(/\.app-shell \.search-progress-row \.secondary-button \{([^}]*)\}/)?.[1] ?? "";
    expect(rule).toContain("flex: 0 0 auto;");
    expect(rule).toContain("white-space: nowrap;");
  });
});
