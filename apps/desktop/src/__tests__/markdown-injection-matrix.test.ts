import { describe, expect, it } from "vitest";
import { renderMarkdownSafe } from "../markdown";

/**
 * Both native surfaces mount this renderer's output with
 * dangerouslySetInnerHTML, so the renderer IS the sanitiser. Testing each new
 * construct on its own leaves the combinations untested, and a combination is
 * where a parser usually gives way: a payload inside a task label inside a
 * nested list inside a quote takes a different path than any of them alone.
 *
 * Every payload is put through every structural context this round added, and
 * the same invariants are asserted on all of them.
 */
const PAYLOADS: [string, string][] = [
  ["script", "<script>alert(1)</script>"],
  ["img onerror", "<img src=x onerror=alert(1)>"],
  ["svg onload", "<svg/onload=alert(1)>"],
  ["attribute break-out", '" onmouseover="alert(1)'],
  ["quote break-out", "'><script>alert(1)</script>"],
  ["javascript url", "javascript:alert(1)"],
  ["iframe", '<iframe src="https://example.invalid"></iframe>'],
  ["anchor", '<a href="https://example.invalid">x</a>'],
  ["style", "<style>body{display:none}</style>"],
  ["unterminated comment", "<!--><script>alert(1)</script>"],
  ["nul forging a break", "\u0000<script>alert(1)</script>"],
  ["entity-encoded script", "&lt;script&gt;alert(1)&lt;/script&gt;"],
  ["backslash escape", "\\<script\\>alert(1)\\</script\\>"]
];

const CONTEXTS: [string, (payload: string) => string][] = [
  ["paragraph", (p) => p],
  ["heading", (p) => `# ${p}`],
  ["closed heading", (p) => `## ${p} ##`],
  ["setext heading", (p) => `${p}\n=====`],
  ["bullet", (p) => `- ${p}`],
  ["task", (p) => `- [ ] ${p}`],
  ["checked task", (p) => `- [x] ${p}`],
  ["nested bullet", (p) => `- outer\n  - ${p}`],
  ["deep nested bullet", (p) => `- a\n  - b\n    - ${p}`],
  ["ordered", (p) => `7. ${p}`],
  ["quote", (p) => `> ${p}`],
  ["nested quote", (p) => `> > ${p}`],
  ["quote holding a list", (p) => `> - ${p}`],
  ["front matter value", (p) => `---\nname: ${p}\n---\n\nbody`],
  ["front matter key", (p) => `---\n${p}: value\n---\n\nbody`],
  ["front matter block", (p) => `---\ntools:\n  - ${p}\n---\n\nbody`],
  ["reference target", (p) => `[label][x]\n\n[x]: ${p}`],
  ["reference label", (p) => `[label][${p}]\n\n[${p}]: docs/a.md`],
  ["shortcut reference", (p) => `[${p}]\n\n[${p}]: docs/a.md`],
  ["inline link target", (p) => `[label](${p})`],
  ["inline image target", (p) => `![label](${p})`],
  ["autolink", (p) => `<${p}>`],
  ["emphasis", (p) => `*${p}*`],
  ["strong", (p) => `**${p}**`],
  ["strikethrough", (p) => `~~${p}~~`],
  ["code span", (p) => `\`${p}\``],
  ["fence", (p) => `\`\`\`\n${p}\n\`\`\``],
  ["fence info string", (p) => `\`\`\`${p}\nbody\n\`\`\``],
  ["indented code", (p) => `    ${p}`],
  ["table cell", (p) => `| a | b |\n| --- | --- |\n| ${p} | c |`],
  ["table header", (p) => `| ${p} | b |\n| --- | --- |\n| c | d |`],
  ["hard break", (p) => `line  \n${p}`],
  ["after a rule", (p) => `---\n\n${p}`],
  ["escaped", (p) => `\\${p}`],
  ["comment", (p) => `before <!-- ${p} --> after`]
];

/** Every tag this renderer is allowed to emit. Anything else in the output came
 * from the document, which would mean escaping failed. Checking the ALLOWED set
 * rather than a blocklist means a tag nobody thought of is a failure too. */
const EMITTED_TAGS = new Set([
  "p", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "blockquote",
  "pre", "code", "em", "strong", "del", "a", "span", "br", "hr",
  "table", "thead", "tbody", "tr", "th", "td", "div", "dl", "dt", "dd", "input"
]);

/** Real tags only. Escaped text carries `&lt;`, so a `<` in the output is always
 * one this renderer wrote - which is what makes this check meaningful. */
function tagsIn(html: string): string[] {
  return html.match(/<\/?[a-zA-Z][^>]*>/g) ?? [];
}

/** Every attribute this renderer is allowed to emit. Checking the ALLOWED set is
 * what makes an `onerror` impossible rather than merely unlikely - and it does
 * not mistake a payload sitting harmlessly INSIDE a quoted value for one. */
const EMITTED_ATTRIBUTES = new Set([
  "class", "href", "data-local-path", "data-help", "type", "disabled", "checked", "style", "start"
]);

/** The attribute names of one tag, with quoted values removed first so text
 * inside a value can never be mistaken for a name. */
function attributeNames(tag: string): string[] {
  const skeleton = tag
    .replace(/"[^"]*"/g, '""')
    .replace(/^<\/?\s*[a-zA-Z0-9]+/, "")
    .replace(/\/?>$/, "");
  return (skeleton.match(/[a-zA-Z-]+/g) ?? []).map((name) => name.toLowerCase());
}

function assertInert(html: string, where: string): void {
  for (const tag of tagsIn(html)) {
    const name = (/^<\/?\s*([a-zA-Z0-9]+)/.exec(tag)?.[1] ?? "").toLowerCase();
    expect(EMITTED_TAGS.has(name), `${where}: unexpected tag ${tag}`).toBe(true);
    for (const attribute of attributeNames(tag)) {
      expect(EMITTED_ATTRIBUTES.has(attribute), `${where}: unexpected attribute ${attribute} in ${tag}`).toBe(true);
    }
    for (const attribute of tag.matchAll(/([a-zA-Z-]+)\s*=\s*"([^"]*)"/g)) {
      const [, attributeName, value] = attribute;
      // The only href this renderer ever emits is the inert placeholder.
      if (attributeName.toLowerCase() === "href") {
        expect(value, `${where}: a real href reached the DOM`).toBe("#");
      }
      // A script URL may appear as visible TEXT, but never as a place to go.
      if (attributeName.toLowerCase() === "href" || attributeName.toLowerCase() === "data-local-path") {
        for (const scheme of ["javascript:", "vbscript:", "data:"]) {
          expect(value.toLowerCase(), `${where}: ${scheme} reached ${attributeName}`).not.toContain(scheme);
        }
      }
      if (attributeName.toLowerCase() === "style") {
        expect(value, `${where}: an unexpected style reached the DOM`).toMatch(/^text-align: (left|center|right)$/);
      }
    }
  }
}

describe("no construct can smuggle markup into the reader", () => {
  for (const [contextName, wrap] of CONTEXTS) {
    it(`keeps a payload inert in a ${contextName}`, () => {
      for (const [payloadName, payload] of PAYLOADS) {
        const where = `${payloadName} in a ${contextName}`;
        assertInert(renderMarkdownSafe(wrap(payload)).html, where);
        assertInert(renderMarkdownSafe(wrap(payload), { localLinks: "inert" }).html, `${where} (inert)`);
      }
    });
  }

  it("keeps a payload inert when the contexts are nested inside each other", () => {
    for (const [payloadName, payload] of PAYLOADS) {
      for (const [outerName, outer] of CONTEXTS) {
        for (const [innerName, inner] of CONTEXTS.slice(0, 12)) {
          const source = outer(inner(payload).split("\n").join(" "));
          assertInert(
            renderMarkdownSafe(source).html,
            `${payloadName} in a ${innerName} inside a ${outerName}`
          );
        }
      }
    }
  });

  it("stays fast while doing it, because this renderer blocks painting", () => {
    const started = Date.now();
    for (const [, payload] of PAYLOADS) {
      for (const [, wrap] of CONTEXTS) {
        renderMarkdownSafe(wrap(payload).repeat(20));
      }
    }
    expect(Date.now() - started).toBeLessThan(2000);
  });
});
