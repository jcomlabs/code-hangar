import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { foldSearchText } from "../projectVisibility";

/**
 * Search folds text twice: here, and again in Rust for the real catalog
 * (`hangar-nav::fold_search_text`, which the database stores and the scorer
 * re-derives). They disagreed before this corpus existed — the frontend stripped
 * accents and the backend did not — so a project could pass the sidebar filter
 * and score zero in quick open, disappearing without an error.
 *
 * `crates/hangar-nav/src/lib.rs` asserts the same `shared` cases. Anything that
 * only holds here belongs in `frontendOnly`, with the reason written down.
 */
type FoldCase = { input: string; folded: string; why?: string };
const corpus = JSON.parse(
  readFileSync(new URL("../../../../fixtures/search/fold-corpus.json", import.meta.url), "utf8")
) as { shared: FoldCase[]; frontendOnly: FoldCase[] };

describe("the search fold both editions share", () => {
  it("still carries the cases worth pinning", () => {
    expect(corpus.shared.length, "the shared corpus was gutted").toBeGreaterThanOrEqual(20);
    expect(corpus.frontendOnly.length).toBeGreaterThan(0);
    for (const entry of corpus.frontendOnly) {
      expect(entry.why, `${entry.input} widens the fold without saying why`).toBeTruthy();
    }
  });

  for (const { input, folded, why } of corpus.shared) {
    it(`folds ${JSON.stringify(input)} the way the database does${why ? ` — ${why}` : ""}`, () => {
      expect(foldSearchText(input)).toBe(folded);
    });
  }
});

describe("what the frontend folds and the database cannot", () => {
  for (const { input, folded } of corpus.frontendOnly) {
    it(`folds ${JSON.stringify(input)} wider, never differently`, () => {
      expect(foldSearchText(input)).toBe(folded);
    });
  }
});

describe("folding is a superset of lowercasing, never a replacement for it", () => {
  it("leaves ASCII exactly as lowercasing left it", () => {
    for (const value of ["README.md", "Cargo.toml", "src/App.tsx", "HANGAR-2026"]) {
      expect(foldSearchText(value)).toBe(value.toLowerCase());
    }
  });

  it("does not depend on the host locale", () => {
    // toLocaleLowerCase turns "I" into "ı" on a Turkish host. The same query has
    // to behave the same on every machine, and the same as the backend.
    expect(foldSearchText("ISTANBUL")).toBe("istanbul");
    expect(foldSearchText("Ilha")).toBe("ilha");
  });
});
