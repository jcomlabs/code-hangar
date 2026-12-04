import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { splitWalkthroughAnswer, WalkthroughAnswer } from "../views/WalkthroughAnswer";

const sections = [
  { id: "s1", title: "Opening", startLine: 1, endLine: 5 },
  { id: "s2", title: "Details", startLine: 6, endLine: 12 }
];

describe("walkthrough response section association", () => {
  it("uses exact IDs rather than response position and renders local labels", () => {
    const answer = { text: "Introduction\n[section:s2]\nSecond body\n[section:s1]\nFirst body", sections };
    const parts = splitWalkthroughAnswer(answer)!;
    expect(parts.map((part) => part.section?.id)).toEqual([undefined, "s2", "s1"]);
    const html = renderToStaticMarkup(createElement(WalkthroughAnswer, { answer }));
    expect(html).toContain("Lines 6–12");
    expect(html.indexOf("Details")).toBeLessThan(html.indexOf("Second body"));
    expect(html).not.toContain("[section:");
  });

  it.each([
    "[section:s1]\nOne", // missing section
    "[section:s1]\nOne\n[section:s2]\nTwo\n[section:s1]\nAgain", // duplicate
    "[section:s1]\nOne\n[section:s2]\nTwo\n[section:other]\nUnknown",
    "[section:s1]\n[section:s2]\nTwo", // empty section
    "Unstructured answer"
  ])("preserves an unmatched answer with an explicit limitation: %s", (text) => {
    expect(splitWalkthroughAnswer({ text, sections })).toBeNull();
    const html = renderToStaticMarkup(createElement(WalkthroughAnswer, { answer: { text, sections } }));
    expect(html).toContain("answer part by part as asked, so its whole answer is shown in one piece");
    expect(html).not.toContain("<h4>Opening</h4>");
  });

  it("does not treat fenced or indented examples as response markers", () => {
    const text = "[section:s1]\nExample:\n````md\n[section:s2]\n```\n[section:s1]\n````\n    [section:s2]\n[section:s2]\nReal second section";
    const parts = splitWalkthroughAnswer({ text, sections })!;
    expect(parts).toHaveLength(2);
    expect(parts[0].text).toContain("    [section:s2]");
    expect(parts[1].text).toBe("Real second section");
  });

  it("escapes section labels independently of model Markdown", () => {
    const answer = { text: "[section:s1]\nBody", sections: [{ ...sections[0], title: '<img src=x onerror="alert(1)">' }] };
    const html = renderToStaticMarkup(createElement(WalkthroughAnswer, { answer }));
    expect(html).toContain("&lt;img");
    expect(html).not.toContain("<img");
  });
});
