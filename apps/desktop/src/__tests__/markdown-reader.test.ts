import { describe, expect, it, vi } from "vitest";

import { markdownDocumentLink, markdownHeadingAnchors, scrollToMarkdownFragment } from "../views/project-center/markdownReader";

describe("Markdown document navigation", () => {
  it("assigns unambiguous anchors to duplicate and already-suffixed headings", () => {
    const outline = markdownHeadingAnchors([
      { text: "Overview", level: 1 },
      { text: "Overview", level: 2 },
      { text: "Overview-1", level: 2 },
      { text: "Overview", level: 3 }
    ]);
    expect(outline.map((heading) => heading.id)).toEqual(["overview", "overview-1", "overview-1-1", "overview-2"]);
    expect(outline.map((heading) => heading.level)).toEqual([1, 2, 2, 3]);
  });

  it("preserves Unicode words and existing document anchors without duplicate ids", () => {
    expect(markdownHeadingAnchors([
      { text: " Instalação: código & AI! ", level: 2 },
      { text: "项目 文档", level: 3 },
      { text: "Notes", level: 2 }
    ], ["notes"])).toEqual([
      { id: "instalação-código--ai", text: "Instalação: código & AI!", level: 2 },
      { id: "项目-文档", text: "项目 文档", level: 3 },
      { id: "notes-1", text: "Notes", level: 2 }
    ]);
  });

  it("separates a relative file path from its decoded heading fragment", () => {
    expect(markdownDocumentLink("docs/guide%20two.md#instala%C3%A7%C3%A3o")).toEqual({
      path: "docs/guide%20two.md", fragment: "instalação"
    });
    expect(markdownDocumentLink("#overview")).toEqual({ path: "", fragment: "overview" });
    expect(markdownDocumentLink("#")).toEqual({ path: "", fragment: "" });
    expect(markdownDocumentLink("README.md")).toEqual({ path: "README.md", fragment: null });
    expect(markdownDocumentLink("#bad%escape")).toEqual({ path: "", fragment: "bad%escape" });
  });

  it("scrolls and transfers keyboard focus only to an exact anchor in the visible document", () => {
    const heading = { id: "intro", scrollIntoView: vi.fn(), focus: vi.fn() };
    const root = { querySelector: () => null, querySelectorAll: () => [heading], scrollIntoView: vi.fn(), focus: vi.fn() };
    expect(scrollToMarkdownFragment(root as unknown as HTMLElement, "intro")).toBe(true);
    expect(heading.scrollIntoView).toHaveBeenCalledWith({ block: "start" });
    expect(heading.focus).toHaveBeenCalledWith({ preventScroll: true });
    expect(scrollToMarkdownFragment(root as unknown as HTMLElement, "absent")).toBe(false);
    expect(scrollToMarkdownFragment(root as unknown as HTMLElement, "#intro")).toBe(false);
    expect(scrollToMarkdownFragment(root as unknown as HTMLElement, "")).toBe(true);
    expect(root.scrollIntoView).toHaveBeenCalledOnce();
  });

  it.each(["#instala%C3%A7%C3%A3o-1", "guide.md#instala%C3%A7%C3%A3o-1"])(
    "follows %s in a freshly rendered Viewer document without an outline",
    (target) => {
      const headings = ["Instalação", "Instalação"].map((textContent) => ({
        textContent, tagName: "H2", id: "", tabIndex: 0, scrollIntoView: vi.fn(), focus: vi.fn()
      }));
      const root = {
        querySelector: () => headings.find((heading) => !heading.id) ?? null,
        querySelectorAll: (selector: string) => selector === "[id]" ? headings.filter((heading) => heading.id) : headings
      } as unknown as HTMLElement;
      const { fragment } = markdownDocumentLink(target);
      expect(scrollToMarkdownFragment(root, fragment!)).toBe(true);
      expect(headings.map((heading) => heading.id)).toEqual(["instalação", "instalação-1"]);
      expect(headings[0].scrollIntoView).not.toHaveBeenCalled();
      expect(headings[1].scrollIntoView).toHaveBeenCalledWith({ block: "start" });
      expect(headings[1].focus).toHaveBeenCalledWith({ preventScroll: true });
    }
  );
});
