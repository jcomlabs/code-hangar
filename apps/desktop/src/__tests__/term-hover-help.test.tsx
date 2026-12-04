// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { Term } from "../Term";
import { TERM_HELP } from "../termHelp";
import { CONNECTOR_TERM_HELP } from "../views/connectorTermHelp";

// Owner request (13 Oct 2026): a detailed explanation on hover over words a
// newcomer may hesitate over, even when they aren't clickable, marked with a
// subtle dotted underline. The explanation goes through the existing status-bar
// help (data-help), never a native title tooltip.

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;

function renderTerm(help: string, word: string) {
  return renderToStaticMarkup(createElement("p", null, "Before ", createElement(Term, { help, children: word }), " after."));
}

describe("Term: hover help on a word", () => {
  const help = "A rough estimate of the space you'd get back.";
  const html = renderTerm(help, "Space you could free");
  const term = html.match(/<span class="term"[^>]*>([^<]*)<\/span>/);

  it("renders the word with the dotted-underline class and carries data-help", () => {
    expect(term?.[1]).toBe("Space you could free");
    expect(term?.[0]).toContain(`data-help="${help.replace(/'/g, "&#x27;")}"`);
  });

  it("is reachable by keyboard, so focus shows the help too", () => {
    expect(term?.[0]).toContain('tabindex="0"');
    // The status bar reads data-help on focus as well as on mouseover (App.tsx).
    const app = read("../App.tsx");
    expect(app).toMatch(/onMouseOver=\{updateHoverHelp\}\s*onFocus=\{updateHoverHelp\}/);
    expect(app).toContain('closest<HTMLElement>("[data-help]")?.dataset.help');
  });

  it("gives screen readers the same explanation as its description, without a native tooltip", () => {
    const describedBy = term?.[0].match(/aria-describedby="([^"]+)"/)?.[1];
    expect(describedBy).toBeTruthy();
    const description = html.match(new RegExp(`<span id="${describedBy}" hidden="" style="display:none">([^<]*)</span>`));
    expect(description?.[1]).toBe(help.replace(/'/g, "&#x27;"));
    expect(html).not.toContain("title=");
    expect(html).not.toContain('role="tooltip"');
  });

  it("gives each Term its own description id", () => {
    const two = renderToStaticMarkup(createElement("p", null, createElement(Term, { help: "One.", children: "a" }), createElement(Term, { help: "Two.", children: "b" })));
    const ids = [...two.matchAll(/aria-describedby="([^"]+)"/g)].map((match) => match[1]);
    expect(ids).toHaveLength(2);
    expect(new Set(ids).size).toBe(2);
  });

  it("styles the underline after the OLED theme block, scoped to the app shell", () => {
    const css = read("../styles.css");
    const rule = css.match(/\.app-shell \.term \{([^}]+)\}/);
    expect(rule?.[1]).toContain("text-decoration-style: dotted");
    expect(rule?.[1]).toContain("currentColor");
    expect(css).toMatch(/\.app-shell \.term:focus-visible \{[^}]*outline: 2px solid var\(--accent\)/);
    expect(css.indexOf(".app-shell .term {")).toBeGreaterThan(css.lastIndexOf('[data-theme="oled"]'));
  });
});

describe("Term explanations follow the voice guide", () => {
  const all = { ...TERM_HELP, ...CONNECTOR_TERM_HELP };

  it("keeps each explanation to at most two sentences and 35 words, with no em dash", () => {
    for (const [key, text] of Object.entries(all)) {
      const sentences = text.split(/(?<=[.!?])\s+/).filter(Boolean);
      expect(sentences.length, key).toBeLessThanOrEqual(2);
      expect(text.split(/\s+/).length, key).toBeLessThanOrEqual(35);
      expect(text, key).not.toMatch(/—/);
    }
  });

  it("keeps the AI Connector's words out of the shared explanations", () => {
    for (const text of Object.values(TERM_HELP)) {
      expect(text).not.toMatch(/Jev|General AI|Second opinion|second opinion|connected AI app|Explain with AI/);
    }
  });

  it("is used on the screens a newcomer meets first", () => {
    const uses: Record<string, string[]> = {
      "../views/OverviewView.tsx": ["TERM_HELP.lastReviewed", "TERM_HELP.firstScan"],
      "../views/ReviewImpactView.tsx": ["TERM_HELP.spaceYouCouldFree", "TERM_HELP.filesElsewhere", "TERM_HELP.linkCheck", "TERM_HELP.privateAndProtected", "TERM_HELP.recoveryFolder", "TERM_HELP.checkedCopy"],
      "../views/RecoveryView.tsx": ["TERM_HELP.safetyArchive", "TERM_HELP.needsSafetyArchive", "TERM_HELP.mustStay", "TERM_HELP.pastActions"],
      "../views/DeleteFilesDialog.tsx": ["TERM_HELP.keptAsOneItem"],
      "../views/RecapView.tsx": ["TERM_HELP.sources", "TERM_HELP.markedReviewed", "TERM_HELP.git"],
      "../views/DecisionProviderSettings.tsx": ["CONNECTOR_TERM_HELP.secondOpinion", "CONNECTOR_TERM_HELP.linkHold"],
      "../views/DecisionProviderReview.tsx": ["CONNECTOR_TERM_HELP.secondOpinion", "CONNECTOR_TERM_HELP.linkHold"],
      "../views/SettingsView.tsx": ["CONNECTOR_TERM_HELP.cliProfile", "CONNECTOR_TERM_HELP.extraPermissions"]
    };
    for (const [file, keys] of Object.entries(uses)) {
      const source = read(file);
      for (const key of keys) expect(source, `${file} ${key}`).toContain(`<Term help={${key}}>`);
    }
    // Settings › AI assistance explains its three names inline (Connector-only JSX).
    const app = read("../App.tsx");
    for (const word of ["General AI", "Jev", "Second opinion", "Connected AI apps"]) {
      expect(app).toMatch(new RegExp(`<Term help="[^"]{40,}">${word}</Term>`));
    }
  });
});
