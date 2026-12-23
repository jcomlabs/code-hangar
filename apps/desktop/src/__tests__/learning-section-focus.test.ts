// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { createLearningSectionRefs, revealBelowStickyHeader, stickyHeaderCover } from "../learningSectionFocus";

function disclosure(parent: HTMLDetailsElement | null = null) {
  const focus = vi.fn();
  const element = {
    open: false,
    isConnected: true,
    parentElement: parent ? { closest: () => parent } : null,
    querySelector: vi.fn(() => ({ focus })),
    scrollIntoView: vi.fn()
  } as unknown as HTMLDetailsElement;
  return { element, focus };
}

function animationFrames() {
  const callbacks: (() => void)[] = [];
  const request = vi.fn((callback: () => void) => { callbacks.push(callback); return callbacks.length; });
  const cancel = vi.fn();
  return { request, cancel, callbacks };
}

describe("tutorial section focus waits for the real lazy-route mount", () => {
  it("opens manual setup and every ancestor when the target mounts after the initial route fallback", () => {
    const frames = animationFrames();
    const shown = vi.fn();
    const refs = createLearningSectionRefs("manual-tools", shown, frames);
    // Settings route committed a Suspense fallback: no target ref exists yet.
    expect(frames.request).not.toHaveBeenCalled();
    expect(shown).not.toHaveBeenCalled();

    const outer = disclosure();
    const inner = disclosure(outer.element);
    const manual = disclosure(inner.element);
    const supported = disclosure(outer.element);
    const provider = disclosure();
    // The lazy route now commits all three controls, not just the requested one.
    refs.connectedApps(supported.element);
    refs.manualTools(manual.element);
    refs.provider(provider.element);
    expect(outer.element.open).toBe(true);
    expect(inner.element.open).toBe(true);
    expect(manual.element.open).toBe(true);
    expect(supported.element.open).toBe(false);
    expect(provider.element.open).toBe(false);
    expect(frames.request).toHaveBeenCalledOnce();
    frames.callbacks[0]();
    expect(manual.element.scrollIntoView).toHaveBeenCalledWith({ block: "start", behavior: "auto" });
    expect(manual.focus).toHaveBeenCalledWith({ preventScroll: true });
    expect(shown).toHaveBeenCalledOnce();
  });

  it("ignores an old requested section when a different request wins before the lazy route mounts", () => {
    const oldFrames = animationFrames();
    const oldShown = vi.fn();
    createLearningSectionRefs("manual-tools", oldShown, oldFrames);
    // The old render was still a fallback. React commits only the new refs.
    const frames = animationFrames();
    const shown = vi.fn();
    const refs = createLearningSectionRefs("provider", shown, frames);
    const manual = disclosure();
    const provider = disclosure();
    refs.manualTools(manual.element);
    refs.provider(provider.element);
    expect(manual.element.open).toBe(false);
    expect(provider.element.open).toBe(true);
    expect(oldFrames.request).not.toHaveBeenCalled();
    expect(oldShown).not.toHaveBeenCalled();
    frames.callbacks[0]();
    expect(manual.focus).not.toHaveBeenCalled();
    expect(provider.focus).toHaveBeenCalledOnce();
  });

  it("cancels a queued old focus when React replaces refs for a newer destination", () => {
    const frames = animationFrames();
    const oldShown = vi.fn();
    const oldRefs = createLearningSectionRefs("manual-tools", oldShown, frames);
    const manual = disclosure();
    oldRefs.manualTools(manual.element);
    oldRefs.manualTools(null);
    expect(frames.cancel).toHaveBeenCalledWith(1);
    const shown = vi.fn();
    const refs = createLearningSectionRefs("connected-apps", shown, frames);
    const supported = disclosure();
    refs.connectedApps(supported.element);
    // Even if an already-queued old callback is delivered, it cannot steal focus.
    frames.callbacks[0]();
    frames.callbacks[1]();
    expect(manual.focus).not.toHaveBeenCalled();
    expect(oldShown).not.toHaveBeenCalled();
    expect(supported.focus).toHaveBeenCalledOnce();
    expect(shown).toHaveBeenCalledOnce();
  });

  it("cancels and guards pending focus when the route unmounts", () => {
    const frames = animationFrames();
    const shown = vi.fn();
    const refs = createLearningSectionRefs("manual-tools", shown, frames);
    const manual = disclosure();
    refs.manualTools(manual.element);
    refs.manualTools(null);
    frames.callbacks[0]();
    expect(frames.cancel).toHaveBeenCalledOnce();
    expect(manual.element.scrollIntoView).not.toHaveBeenCalled();
    expect(manual.focus).not.toHaveBeenCalled();
    expect(shown).not.toHaveBeenCalled();
  });

  it("does not focus a disconnected target or reopen disclosures without a pending request", () => {
    const frames = animationFrames();
    const shown = vi.fn();
    const manual = disclosure();
    const refs = createLearningSectionRefs("manual-tools", shown, frames);
    refs.manualTools(manual.element);
    Object.defineProperty(manual.element, "isConnected", { value: false });
    frames.callbacks[0]();
    expect(shown).not.toHaveBeenCalled();
    expect(manual.focus).not.toHaveBeenCalled();

    const inactiveFrames = animationFrames();
    const inactive = createLearningSectionRefs(null, shown, inactiveFrames);
    const later = disclosure();
    inactive.manualTools(later.element);
    expect(later.element.open).toBe(false);
    expect(inactiveFrames.request).not.toHaveBeenCalled();
  });

  it.each(["keys", "second-opinion"] as const)("focuses the %s panel itself without opening or focusing a nested disclosure", (section) => {
    const frames = animationFrames();
    const shown = vi.fn();
    const reveal = vi.fn();
    const refs = createLearningSectionRefs(section, shown, frames, reveal);
    const focus = vi.fn();
    const nested = disclosure();
    const card = { isConnected: true, parentElement: null, querySelector: () => nested.element, focus } as unknown as HTMLElement;
    const other = disclosure();
    refs.provider(other.element);
    (section === "keys" ? refs.keys : refs.secondOpinion)(card);
    expect("open" in card).toBe(false);
    expect(other.element.open).toBe(false);
    frames.callbacks[0]();
    expect(reveal).toHaveBeenCalledExactlyOnceWith(card);
    expect(focus).toHaveBeenCalledWith({ preventScroll: true });
    expect(nested.focus).not.toHaveBeenCalled();
    expect(shown).toHaveBeenCalledOnce();
  });

  it("reveals the section before focusing it, through the reveal it was given", () => {
    const frames = animationFrames();
    const order: string[] = [];
    const refs = createLearningSectionRefs("connected-apps", () => order.push("shown"), frames, () => order.push("revealed"));
    const target = disclosure();
    (target.focus as ReturnType<typeof vi.fn>).mockImplementation(() => order.push("focused"));
    refs.connectedApps(target.element);
    frames.callbacks[0]();
    expect(order).toEqual(["revealed", "focused", "shown"]);
  });

  it("binds App to committed mounts, repeated requests and exact-request consumption", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
    const destination = app.slice(app.indexOf("const openLearningDestination = useCallback"), app.indexOf("const completeLearningTutorial = useCallback"));
    expect(destination).toContain("const learningSectionRefs = useMemo");
    expect(destination).toContain("[learningFocus, primaryView, settingsView]");
    expect(destination).toContain("current === request ? null : current");
    expect(destination).toContain('destination.kind !== "settings" || !destination.section');
    expect(destination).not.toContain("document.getElementById");
    expect(app).toContain('ref={learningSectionRefs.connectedApps} id="learning-connected-apps"');
    expect(app).toContain('ref={learningSectionRefs.manualTools} id="learning-manual-tools"');
    expect(app).toContain('ref={learningSectionRefs.provider} id="learning-provider"');
  });
});

describe("a section opened on from elsewhere stays clear of the sticky Settings header", () => {
  // A small stand-in for Settings › AI assistance: the scroll area (the pane) holds the sticky
  // header and the content. The group section in between says overflow auto, as the real one
  // does, but only scrolls sideways: it isn't the area that moves.
  function page(headerHeight: number, { sticky = true, top = "0px", areaScrolls = true } = {}) {
    const style = new Map<unknown, Partial<CSSStyleDeclaration>>();
    const element = {
      style: { scrollMarginTop: "" },
      scrollIntoView: vi.fn(),
      parentElement: null as unknown
    } as unknown as HTMLElement & { scrollIntoView: ReturnType<typeof vi.fn> };
    const content = { contains: (node: unknown) => node === element, getBoundingClientRect: () => ({ height: 2000 }) };
    const header = { contains: () => false, getBoundingClientRect: () => ({ height: headerHeight }) };
    const footer = { contains: () => false, getBoundingClientRect: () => ({ height: 40 }) };
    const area = { children: [header, content, footer], parentElement: null, scrollHeight: areaScrolls ? 1749 : 676, clientHeight: 676 };
    const group = { parentElement: area, children: [], scrollHeight: 900, clientHeight: 900 };
    Object.assign(element, { parentElement: group });
    style.set(group, { overflowY: "auto", position: "static", top: "auto" });
    style.set(area, { overflowY: "auto", position: "static", top: "auto" });
    style.set(header, { overflowY: "visible", position: sticky ? "sticky" : "static", top });
    style.set(content, { overflowY: "visible", position: "static", top: "auto" });
    style.set(footer, { overflowY: "visible", position: "sticky", top: "auto" });
    const styleOf = (node: Element) => style.get(node) as CSSStyleDeclaration;
    return { element, styleOf };
  }

  it("measures how far the sticky header reaches over the area that scrolls", () => {
    const settings = page(183);
    expect(stickyHeaderCover(settings.element, settings.styleOf)).toBe(183);
    const offset = page(150, { top: "8px" });
    expect(stickyHeaderCover(offset.element, offset.styleOf)).toBe(158);
    const plain = page(183, { sticky: false });
    expect(stickyHeaderCover(plain.element, plain.styleOf)).toBe(0);
    // A page short enough not to scroll has nothing under its header.
    const short = page(183, { areaScrolls: false });
    expect(stickyHeaderCover(short.element, short.styleOf)).toBe(0);
  });

  it("scrolls the section to just below the header, not under it", () => {
    const settings = page(183.4);
    revealBelowStickyHeader(settings.element, settings.styleOf);
    expect(settings.element.style.scrollMarginTop).toBe("196px");
    expect(settings.element.scrollIntoView).toHaveBeenCalledWith({ block: "start", behavior: "auto" });
    // Without a sticky header nothing is added, and an old margin is cleared.
    const plain = page(183, { sticky: false });
    plain.element.style.scrollMarginTop = "196px";
    revealBelowStickyHeader(plain.element, plain.styleOf);
    expect(plain.element.style.scrollMarginTop).toBe("");
    expect(plain.element.scrollIntoView).toHaveBeenCalledOnce();
  });

  it("is what every section target uses by default: the guides' Show me and the count on Settings", () => {
    const source = readFileSync(new URL("../learningSectionFocus.ts", import.meta.url), "utf8");
    expect(source).toContain("reveal: (element: HTMLElement) => void = revealBelowStickyHeader");
    expect(source).toContain('element.style.scrollMarginTop = cover > 0 ? `${Math.ceil(cover) + REVEAL_GAP}px` : "";');
    // The header this clears is the Settings title and tabs, which stay on top while the page scrolls.
    const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8");
    expect(styles).toContain(".tool-workspace-header {\n  position: sticky;\n  z-index: 2;\n  top: 0;");
  });
});
