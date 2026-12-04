import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { renderMarkdownSafe } from "../markdown";

/**
 * The demo project is what a new user sees first, and what the owner reaches for
 * when checking the app by hand. Its prompt file is written the way a real agent
 * prompt is, so the constructs this reader had wrong are on screen the moment
 * the app opens — a regression shows itself instead of waiting for a test run.
 *
 * The same text is on disk under fixtures/markdown-project, which the NATIVE
 * renderer includes at compile time. One text, both renderers.
 */
const systemPrompt = () =>
  (readFileSync(
    new URL("../../../../fixtures/markdown-project/prompts/system.md", import.meta.url),
    "utf8"
  ) as string).replace(/\r\n/g, "\n");

describe("the demo project exercises the constructs the reader had wrong", () => {
  it("carries the same text the browser fixture shows", () => {
    const source = (readFileSync(new URL("../fixtures.ts", import.meta.url), "utf8") as string)
      .replace(/\r\n/g, "\n");
    // Two copies of one text - the on-disk file the native renderer compiles in,
    // and the literal the browser fixture serves. A drift here would quietly end
    // the parity this fixture exists to provide, with nothing to notice it.
    // The literal escapes its backslashes, which is the only difference.
    expect(source).toContain(systemPrompt().trimEnd().replaceAll("\\", "\\\\"));
  });

  it("puts every repaired construct on screen", () => {
    const { html, headings } = renderMarkdownSafe(systemPrompt());

    expect(html, "front matter").toContain('<div class="markdown-frontmatter">');
    expect(html, "front matter value").toContain("<dd>read-only-navigator</dd>");
    expect(html, "three-level nesting").toMatch(/<ul>.*<ul>.*<ul>/s);
    expect(html, "a done task").toContain('<input type="checkbox" disabled checked />');
    expect(html, "an open task").toContain('<input type="checkbox" disabled />');
    expect(html, "a thematic break").toContain("<hr />");
    expect(html, "a quote inside a quote").toMatch(/<blockquote>(?:(?!<\/blockquote>).)*<blockquote>/s);
    expect(html, "numbering the author wrote").toContain('<ol start="7">');
    expect(html, "a hard break").toContain("<br />");
    expect(html, "an escape").toContain("*not emphasis*");
    expect(html, "a reference link").toContain('data-local-path="../docs/overview.md"');

    // And none of the source markers leak through as text.
    for (const marker of ["- [ ]", "- [x]", "\\*", "[overview]:", "---"]) {
      expect(html, `leaked marker ${marker}`).not.toContain(marker);
    }
    expect(headings).toContain("System Prompt");
  });
});

/**
 * The prompt file covers structure — nesting, tasks, quotes, breaks. It has no
 * table, no fenced code, no HTML comment and no script link, so the demo could
 * not show the guarantees this reader is actually sold on. The overview page
 * carries those, and is the page a new reader lands on from the README.
 *
 * It was mirrored into `fixtures.ts` with nothing checking the copy, exactly the
 * drift the prompt file is guarded against. Guarded now as well.
 */
const overview = () =>
  (readFileSync(
    new URL("../../../../fixtures/markdown-project/docs/overview.md", import.meta.url),
    "utf8"
  ) as string).replace(/\r\n/g, "\n");

describe("the demo's overview page shows what the reader refuses to do", () => {
  it("carries the same text the browser fixture shows", () => {
    const source = (readFileSync(new URL("../fixtures.ts", import.meta.url), "utf8") as string)
      .replace(/\r\n/g, "\n");
    // The literal escapes backslashes and backticks; nothing else differs. Order
    // matters — backslashes first, or the escape added for a backtick would
    // itself be escaped.
    const asLiteral = overview().trimEnd().replaceAll("\\", "\\\\").replaceAll("`", "\\`");
    expect(source).toContain(asLiteral);
  });

  it("puts each refusal on screen", () => {
    const { html } = renderMarkdownSafe(overview());

    expect(html, "a table").toContain("<table>");
    expect(html, "column alignment the author chose").toContain('style="text-align: right"');
    expect(html, "fenced code").toContain("<pre><code");
    expect(html, "a blocked remote image").toContain("preview-blocked-inline");
    expect(html, "a local image, named not loaded").toContain("preview-local-image");
    // A `javascript:` target counts as remote, which is what makes it inert.
    expect(html, "an inert script link").toContain("preview-remote-link");
    expect(html, "a link to another page of the project").toContain('data-local-path="../prompts/system.md"');

    // The comment is gone, and nothing inside it was parsed on the way out.
    expect(html, "the comment body").not.toContain("bug worth reporting");
    expect(html, "markup inside the comment").not.toContain("<strong>bold</strong>");

    // Punctuation the author typed, still as typed — the decision this round settled.
    expect(html, "two hyphens, not an en dash").toContain("--locked --offline");
    // `&quot;` is HTML escaping, not a curly quote: what reaches the screen is a
    // straight ". The thing being pinned is that no smart-quote pass ran.
    expect(html, "straight quotes").toContain("&quot;ship it&quot;");
    expect(html, "no curly quotes").not.toMatch(/[“”]/);
    expect(html, "three dots").toContain("three dots...");
    expect(html, "an entity the author wrote").toContain("© 2026");

    // Code stays code: the comment syntax inside the fence must survive as text.
    expect(html, "comment syntax inside a fence").toContain("&lt;!-- not a comment in here --&gt;");

    // And the script target never reaches an attribute a click could follow.
    expect(html, "the script target").not.toContain("javascript:alert");
  });
});

/**
 * The example projects are the first thing a new person sees. Their names are
 * written for people, and they must read the same in the browser preview and in
 * the desktop app, whose seed lives in hangar-db. Only the display name changed:
 * the fixture:// paths, the ids and the folders under fixtures/ did not.
 */
describe("the example projects have plain names everywhere", () => {
  const plainNames: Record<string, string> = {
    "markdown-project": "Example docs project",
    "sensitive-project": "Example with private files",
    "git-like-project": "Example Git project"
  };
  // Every name an earlier build seeded: the originals, then the interim
  // "Example: …" names, which read with two colons in "name: file".
  const previousNames: Record<string, string[]> = {
    "markdown-project": ["Fixture Markdown Project", "Example: notes and docs"],
    "sensitive-project": ["Fixture Sensitive Project", "Example: private files"],
    "git-like-project": ["Fixture Git-like Project", "Example: Git project"]
  };

  it("uses the same names in the browser fixture, the desktop seed and the fixture list", async () => {
    const { fixtureApi } = await import("../fixtures");
    const projects = (await fixtureApi.projectsList()).filter((project) => project.path.startsWith("fixture://"));
    expect(Object.fromEntries(projects.map((project) => [project.path, project.name]))).toEqual(
      Object.fromEntries(Object.entries(plainNames).map(([id, name]) => [`fixture://${id}`, name]))
    );

    const seed = (readFileSync(new URL("../../../../crates/hangar-db/src/lib.rs", import.meta.url), "utf8") as string).replace(/\r\n/g, "\n");
    const manifest = JSON.parse(readFileSync(new URL("../../../../fixtures/manifest.json", import.meta.url), "utf8") as string) as { sets: { id: string; name: string }[] };
    for (const [id, name] of Object.entries(plainNames)) {
      expect(seed, `seed name for ${id}`).toMatch(new RegExp(`id: "${id}",\\s+name: "${name}",[\\s\\S]{0,120}?root: "fixture://${id}"`));
      expect(manifest.sets.find((set) => set.id === id)?.name).toBe(name);
    }
  });

  it("renames an older install's example projects without touching anything else", () => {
    const seed = readFileSync(new URL("../../../../crates/hangar-db/src/lib.rs", import.meta.url), "utf8") as string;
    // The desktop seed runs once, so the rename of an existing install is an
    // UPDATE keyed on the old name and the fixture:// path, never an INSERT.
    // Each startup step runs through `timed_step` (CODEHANGAR_TIMING, W2.1).
    expect(seed).toContain("|| refresh_fixture_names(conn))?;");
    expect(seed).toContain("UPDATE node SET name = ?1 WHERE kind = 'project' AND path = ?2 AND name = ?3");
    for (const [id, names] of Object.entries(previousNames)) {
      expect(seed.replace(/\r\n/g, "\n"), `earlier names of ${id}`).toContain(
        `name: "${plainNames[id]}",\n            previous_names: &[${names.map((name) => `"${name}"`).join(", ")}],`
      );
    }
  });

  it("says example, not fixture, in every example file a person can open", async () => {
    // The files under fixtures/ are what the desktop seed embeds; fixtures.ts is
    // what the browser preview serves. Neither may call itself a fixture.
    const onDisk = [
      "markdown-project/README.md",
      "markdown-project/AGENTS.md",
      "markdown-project/docs/overview.md",
      "markdown-project/prompts/system.md",
      "markdown-project/package.json",
      "markdown-project/src/main.ts",
      "sensitive-project/README.md",
      "git-like-project/README.md",
      "git-like-project/AGENTS.md",
      "git-like-project/src/main.rs"
    ];
    for (const path of onDisk) {
      const text = readFileSync(new URL(`../../../../fixtures/${path}`, import.meta.url), "utf8") as string;
      expect(text, path).not.toMatch(/fixture/i);
    }
    const { fixtureApi } = await import("../fixtures");
    const projects = (await fixtureApi.projectsList()).filter((project) => project.path.startsWith("fixture://"));
    const readmes: string[] = [];
    for (const project of projects) {
      for (const file of await fixtureApi.projectContextFiles(project.id)) {
        const preview = await fixtureApi.filePreview(file.nodeId, "source", false, undefined, project.id);
        expect(preview.source ?? "", `${project.name}: ${file.path}`).not.toMatch(/fixture/i);
        if (file.path === "README.md") readmes.push(preview.source ?? "");
      }
    }
    // Each README was really read, and opens with its project's plain name.
    expect(readmes.map((text) => text.split("\n")[0]).sort()).toEqual(Object.values(plainNames).map((name) => `# ${name}`).sort());
  });
});
