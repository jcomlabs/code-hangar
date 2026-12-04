import { describe, expect, it } from "vitest";
import { renderMarkdownSafe } from "../markdown";

/** A document shaped like a real one, at a requested size. */
function document(kibibytes: number): string {
  const block = [
    "## Section heading",
    "",
    "A paragraph with **bold**, *emphasis*, `inline code` and a [local link](docs/guide.md) in it.",
    "",
    "- a bullet",
    "  - a nested bullet",
    "- [ ] a task",
    "",
    "> a quote",
    "",
    "```ts",
    "const value = compute(input);",
    "```",
    "",
    "| a | b |",
    "| --- | --- |",
    "| 1 | 2 |",
    ""
  ].join("\n");
  const target = kibibytes * 1024;
  let text = "";
  while (text.length < target) text += block;
  return text.slice(0, target);
}

function milliseconds(source: string): number {
  const started = performance.now();
  renderMarkdownSafe(source, { localLinks: "inert" });
  return performance.now() - started;
}

/**
 * This renderer blocks painting, and it has been made super-linear twice before
 * — the comments in markdown.ts record an unbounded emphasis scan that cost
 * ~180ms on 15 KB and a 40 KB line that took MINUTES. This is the guard for that
 * class of mistake.
 *
 * It compares a 16x size span rather than successive doublings, on purpose. A
 * per-doubling ratio cannot tell quadratic from noise: quadratic shows 2.0 per
 * doubling, and an ordinary loaded machine produced 2.68 on identical input
 * while this was being written. Across 16x the two are unmistakable — linear is
 * about 16x the time, quadratic about 256x — so the bound below has a wide
 * margin and still fails loudly on a real regression.
 */
describe("how the reader scales", () => {
  it("costs about what a linear parser costs, across a 16x span", () => {
    const small = document(64);
    const large = document(1024);
    // Warm the JIT on both shapes so the first measurement is not the outlier.
    milliseconds(small);
    milliseconds(large);

    const smallMs = Math.max(milliseconds(small), 1);
    const largeMs = milliseconds(large);
    const growth = largeMs / smallMs;

    expect(
      growth,
      `16x the document cost ${growth.toFixed(1)}x the time (${smallMs.toFixed(1)}ms -> ${largeMs.toFixed(1)}ms); linear is about 16x and quadratic about 256x`
    ).toBeLessThan(48);
  }, 120000);

  it("stays linear on a line of unclosed brackets, with and without link definitions", () => {
    // Each `[` looked for its `]` across the whole rest of the text, even though
    // a bracket further away than the target window is never used.
    const brackets = (kibibytes: number, prefix: string) => prefix + "[a ".repeat(Math.floor((kibibytes * 1024) / 3));
    for (const prefix of ["", "[guide]: docs/guide.md\n\n"]) {
      const small = brackets(32, prefix);
      const large = brackets(512, prefix);
      milliseconds(small);
      const smallMs = Math.max(milliseconds(small), 1);
      const largeMs = milliseconds(large);
      expect(largeMs / smallMs, `16x the brackets cost ${(largeMs / smallMs).toFixed(1)}x the time (${smallMs.toFixed(1)}ms -> ${largeMs.toFixed(1)}ms)`).toBeLessThan(48);
    }
  }, 120000);

  it("still pairs a bracket at the edge of the target window, and not one past it", () => {
    const within = `[${"a".repeat(2048)}](docs/guide.md)`;
    const beyond = `[${"a".repeat(2049)}](docs/guide.md)`;
    expect(renderMarkdownSafe(within, { localLinks: "inert" }).links.map((link) => link.target)).toEqual(["docs/guide.md"]);
    expect(renderMarkdownSafe(beyond, { localLinks: "inert" }).links).toEqual([]);
    const reference = `[guide]: docs/guide.md\n\n[${"b".repeat(2040)}][guide] and [${"c".repeat(2049)}][guide]`;
    // The over-long text is not a link; only its trailing [guide] shortcut is.
    expect(renderMarkdownSafe(reference, { localLinks: "inert" }).links.map((link) => link.label.length)).toEqual([2040, 5]);
  });

  it("costs about what plain text costs on a line of unpaired emphasis markers", () => {
    // Each opener looked up to 500 characters ahead for its closing marker, so a
    // line of unpaired `*` or `_` cost about six times plain text of the same
    // size: 1 MB of "*a " took over a second. Now every opener is one lookup in
    // a table built in a single pass. Compared with plain text, not with itself,
    // because a 500-step scan per marker still grows linearly.
    const best = (source: string) => Math.min(milliseconds(source), milliseconds(source), milliseconds(source), milliseconds(source), milliseconds(source));
    const plain = "abc ".repeat(128 * 1024);
    for (const unit of ["*a ", "_a "]) {
      const markers = unit.repeat(Math.floor(plain.length / unit.length));
      milliseconds(plain);
      milliseconds(markers);
      const plainMs = Math.max(best(plain), 1);
      const markerMs = best(markers);
      expect(
        markerMs / plainMs,
        `a line of "${unit}" cost ${(markerMs / plainMs).toFixed(1)}x plain text of the same size (${plainMs.toFixed(1)}ms -> ${markerMs.toFixed(1)}ms)`
      ).toBeLessThan(2.5);
    }
  }, 120000);

  it("still closes emphasis at the edge of its 500-character window, and not one past it", () => {
    for (const marker of ["*", "_"]) {
      const within = renderMarkdownSafe(`${marker}${"a".repeat(499)}${marker}`, { localLinks: "inert" }).html;
      const beyond = renderMarkdownSafe(`${marker}${"a".repeat(500)}${marker}`, { localLinks: "inert" }).html;
      expect(within).toBe(`<p><em>${"a".repeat(499)}</em></p>`);
      expect(beyond).toBe(`<p>${marker}${"a".repeat(500)}${marker}</p>`);
    }
    // A code span inside moves the scan past it, even beyond the window's end.
    expect(renderMarkdownSafe(`*see \`${"x".repeat(600)}\` here*`, { localLinks: "inert" }).html).not.toContain("<em>");
    expect(renderMarkdownSafe("*see `a.ts` here*", { localLinks: "inert" }).html).toBe("<p><em>see <code>a.ts</code> here</em></p>");
  });

  it("stays linear on a line of code spans once the document holds a comment", () => {
    // Stripping comments searched the rest of the line for `<!--` again at every
    // backtick, so one comment anywhere made a line of code spans quadratic:
    // 1 MB of "`a` " took about 2 s.
    const spans = (kibibytes: number) => "Notes <!-- hidden -->\n\n" + "`a` ".repeat(Math.floor((kibibytes * 1024) / 4));
    const small = spans(32);
    const large = spans(512);
    milliseconds(small);
    const smallMs = Math.max(Math.min(milliseconds(small), milliseconds(small), milliseconds(small)), 1);
    const largeMs = milliseconds(large);
    expect(largeMs / smallMs, `16x the spans cost ${(largeMs / smallMs).toFixed(1)}x the time (${smallMs.toFixed(1)}ms -> ${largeMs.toFixed(1)}ms)`).toBeLessThan(48);
  }, 120000);

  it("keeps every code span on such a line, and still hides every comment", () => {
    const rendered = renderMarkdownSafe(`<!-- hidden -->${"`<!--` ".repeat(1000)}<!-- gone -->visible`, { localLinks: "inert" });
    expect(rendered.html.match(/<code>&lt;!--<\/code>/g)).toHaveLength(1000);
    expect(rendered.html).not.toContain("hidden");
    expect(rendered.html).not.toContain("gone");
    expect(rendered.html).toContain("visible");
    // A span closes only on a run of its own length, so a shorter or longer run
    // in between neither closes it nor lets a comment marker out of it.
    expect(renderMarkdownSafe("Keep ``a` <!-- x --> b`` end", { localLinks: "inert" }).html)
      .toBe("<p>Keep <code>a` &lt;!-- x --&gt; b</code> end</p>");
    expect(renderMarkdownSafe("Keep `a`` <!-- x --> b` end", { localLinks: "inert" }).html)
      .toBe("<p>Keep <code>a`` &lt;!-- x --&gt; b</code> end</p>");
    expect(renderMarkdownSafe("Keep `a` <!-- one --> and ``b`` <!-- two --> end `c", { localLinks: "inert" }).html)
      .toBe("<p>Keep <code>a</code>  and <code>b</code>  end `c</p>");
    // A span from the line's first character to its last, with a longer run inside.
    expect(renderMarkdownSafe("`a``` <!-- x --> `", { localLinks: "inert" }).html)
      .toBe("<p><code>a``` &lt;!-- x --&gt; </code></p>");
  });

  it("finds the next comment and code span again after a line opens with a comment", () => {
    // Not in the parity corpus (markdown-comment-parity.test.ts): CommonMark reads a
    // line that starts with `<!--` as an HTML block, so the native renderer shows the
    // rest of it as plain text and hides `<!-- b -->` too. Here it is Markdown.
    expect(renderMarkdownSafe("<!-- a --> `<!-- b -->` c <!-- d --> e", { localLinks: "inert" }).html)
      .toBe("<p><code>&lt;!-- b --&gt;</code> c  e</p>");
    // The same once a comment from the line above closes mid-line.
    expect(renderMarkdownSafe("<!-- one\nstill --> `<!-- two -->` three", { localLinks: "inert" }).html)
      .toBe("<p><code>&lt;!-- two --&gt;</code> three</p>");
  });

  it("renders a document as large as the reader will ever hand it without a long pause", () => {
    // The preview limit is 2 MiB, so this is the worst case that can arrive.
    expect(milliseconds(document(2048))).toBeLessThan(4000);
  }, 120000);
});
