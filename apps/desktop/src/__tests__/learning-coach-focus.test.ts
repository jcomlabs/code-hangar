import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { restoreLearningGuideFocus } from "../views/LearningCenter";

function focusFixture() {
  const document = {
    activeElement: null as FocusElement | null,
    body: null as FocusElement | null,
    documentElement: null as FocusElement | null,
    defaultView: { getComputedStyle: (element: FocusElement) => element.style }
  };
  class FocusElement {
    ownerDocument = document;
    parentElement: FocusElement | null = null;
    isConnected = true;
    tabIndex = 0;
    disabled = false;
    hidden = false;
    style = { display: "block", visibility: "visible", opacity: "1", contentVisibility: "visible" };
    focus = vi.fn(() => { document.activeElement = this; });
    getClientRects() { return this.hidden ? [] : [{}]; }
    closest() { return null; }
    hasAttribute(name: string) { return name === "tabindex"; }
    matches() { return this.disabled; }
    contains(element: FocusElement) {
      for (let current: FocusElement | null = element; current; current = current.parentElement) if (current === this) return true;
      return false;
    }
  }
  document.body = new FocusElement();
  document.documentElement = new FocusElement();
  document.activeElement = document.body;
  return { document, node: () => new FocusElement() };
}
const element = (value: unknown) => value as HTMLElement;

describe("learning guide focus across reading, practice and minimized modes", () => {
  it.each(["Close tutorial", "Finish", "minimized guide unmount"])("returns to the last focused workspace control after %s removes the focused guide", () => {
    const { document, node } = focusFixture();
    const surface = node();
    surface.isConnected = false;
    const original = node();
    original.isConnected = false; // Help & tutorials unmounted at Show this step.
    const destination = node();
    const headerGuide = node();
    restoreLearningGuideFocus(element(surface), [element(destination), element(original), element(headerGuide)]);
    expect(document.activeElement).toBe(destination);
    expect(original.focus).not.toHaveBeenCalled();
    expect(headerGuide.focus).not.toHaveBeenCalled();
  });

  it("falls back to the actual header Guide control when navigation removed the launch card and destination", () => {
    const { document, node } = focusFixture();
    const surface = node();
    const removedShowStep = node();
    removedShowStep.isConnected = false;
    const removedCard = node();
    removedCard.isConnected = false;
    const headerGuide = node();
    restoreLearningGuideFocus(element(surface), [element(removedShowStep), element(removedCard), element(headerGuide)]);
    expect(document.activeElement).toBe(headerGuide);
  });

  it("retains the modal's existing visible opener when it already restored focus", () => {
    const { document, node } = focusFixture();
    const original = node();
    const headerGuide = node();
    document.activeElement = original;
    restoreLearningGuideFocus(element(node()), [element(headerGuide)]);
    expect(document.activeElement).toBe(original);
    expect(headerGuide.focus).not.toHaveBeenCalled();
  });

  it("never steals focus from a new dialog or deliberately focused workspace control", () => {
    const { document, node } = focusFixture();
    const external = node();
    const previous = node();
    document.activeElement = external;
    restoreLearningGuideFocus(element(node()), [element(previous)]);
    expect(document.activeElement).toBe(external);
    expect(previous.focus).not.toHaveBeenCalled();
  });

  it("rejects body, disabled and CSS-hidden saved targets instead of stranding keyboard focus", () => {
    const { document, node } = focusFixture();
    const disabled = node(); disabled.disabled = true;
    const hidden = node(); hidden.style.display = "none";
    const faded = node(); faded.style.opacity = "0";
    const fallback = node();
    restoreLearningGuideFocus(element(node()), [element(document.body), element(disabled), element(hidden), element(faded), element(fallback)]);
    expect(document.activeElement).toBe(fallback);
  });

  it("tracks all three real surfaces, cleans up the listener and restores only after final commit", () => {
    const source = readFileSync(new URL("../views/LearningCenter.tsx", import.meta.url), "utf8") as string;
    expect(source).toContain('ref={surfaceRef} className="learning-dialog-backdrop"');
    expect(source).toContain('ref={setGuideSurface} className="learning-dialog learning-coach"');
    expect(source).toContain("resumeRef.current = element; setGuideSurface(element)");
    expect(source).toContain('addEventListener("focusin", rememberExternalFocus)');
    expect(source).toContain('removeEventListener("focusin", rememberExternalFocus)');
    expect(source).toContain("queueMicrotask");
    expect(source).toContain("!focusLifecycleMountedRef.current && surface");
    expect(source).toContain("lastExternalFocusRef.current, originalFocus, headerTriggerRef.current");
    expect(source).toContain('surface.closest(".app-shell")?.querySelector<HTMLElement>(\':scope > header.topbar button[aria-label="Guide this area"]\')');
    expect(source).not.toContain("document.querySelector");
    expect(source).not.toContain('addEventListener("keydown"');
  });
});
