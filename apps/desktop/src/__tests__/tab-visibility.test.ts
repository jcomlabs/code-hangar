import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { TabStrip } from "../views/project-center/TabStrip";
import { activeTabScrollLeft } from "../views/project-center/tabVisibility";

const geometry = { scrollLeft: 100, clientWidth: 400, scrollWidth: 1000, viewportLeft: 200, tabLeft: 250, tabRight: 420 };

describe("active file tab visibility", () => {
  it("leaves an already visible tab and manual scroll untouched", () => {
    expect(activeTabScrollLeft(geometry)).toBe(100);
  });
  it("reveals a tab beyond the right edge with its close control", () => {
    expect(activeTabScrollLeft({ ...geometry, tabLeft: 650, tabRight: 820 })).toBe(324);
  });
  it("reveals a tab beyond the left edge", () => {
    expect(activeTabScrollLeft({ ...geometry, tabLeft: 130, tabRight: 300 })).toBe(26);
  });
  it("clamps both ends to the rail's real scroll range", () => {
    expect(activeTabScrollLeft({ ...geometry, tabLeft: 0, tabRight: 170 })).toBe(0);
    expect(activeTabScrollLeft({ ...geometry, tabLeft: 2000, tabRight: 2170 })).toBe(600);
  });
  it("aligns an oversized tab at the start without oscillating", () => {
    expect(activeTabScrollLeft({ ...geometry, tabLeft: 204, tabRight: 804 })).toBe(100);
  });
  it("does not move a hidden zero-width rail", () => {
    expect(activeTabScrollLeft({ ...geometry, clientWidth: 0 })).toBe(100);
  });
  it("identifies the active file without pretending close buttons are tabs", () => {
    const noop = () => undefined;
    const html = renderToStaticMarkup(createElement(TabStrip, {
      tabs: [{ nodeId: 1, projectId: 1, label: "One.md", path: "One.md" }, { nodeId: 2, projectId: 1, label: "Two.md", path: "Two.md" }],
      activeNodeId: 2, draggedTabNodeId: null, tabDropTargetNodeId: null,
      showTabMenu: noop, suppressNextTabClick: () => false, openNode: noop, startTabPointerDrag: noop, closeTab: noop
    }));
    expect(html).toContain('role="group" aria-label="Open files"');
    expect(html.match(/aria-current="page"/g)).toHaveLength(1);
    expect(html).toContain('aria-current="page" data-help="Show Two.md. Drag to reorder the tabs');
    expect(html).toContain('aria-label="Close tab Two.md"');
  });
});
