import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { DIALOG_FOCUSABLE_SELECTOR, canReceiveDialogFocus, dialogFocusableElements, focusDialogInitialControl, focusPageContent, moveDialogFocus, pageContentPane, replayFocusTarget, restoreDialogFocus, shouldFocusPageAfterPalette, topmostDialog } from "../dialogFocus";
import { ChangeAccessDialog } from "../views/project-center/ChangeAccessDialog";

function focusFixture() {
  const document = {
    activeElement: null as FocusElement | null,
    body: null as FocusElement | null,
    documentElement: null as FocusElement | null,
    defaultView: { getComputedStyle: (element: FocusElement) => element.style },
    querySelectorAll: vi.fn(() => { throw new Error("Never discover dialogs from arbitrary document content"); })
  };
  class FocusElement {
    ownerDocument = document;
    parentElement: FocusElement | null = null;
    children: FocusElement[] = [];
    isConnected = true;
    tabIndex = 0;
    explicitTabIndex = false;
    hidden = false;
    inert = false;
    ariaHidden = false;
    disabled = false;
    hiddenInput = false;
    hasLayout = true;
    modal = false;
    initial = false;
    tagName = "BUTTON";
    open = false;
    style = { display: "block", visibility: "visible", opacity: "1", contentVisibility: "visible", zIndex: "auto" };
    focus = vi.fn(() => { document.activeElement = this; });
    add(child: FocusElement) { child.parentElement = this; this.children.push(child); return child; }
    contains(element: FocusElement) { for (let candidate: FocusElement | null = element; candidate; candidate = candidate.parentElement) if (candidate === this) return true; return false; }
    getClientRects() { return this.hasLayout ? [{}] : []; }
    hasAttribute(name: string) { return name === "tabindex" && this.explicitTabIndex; }
    matches(selector: string) {
      if (selector === "[data-dialog-initial-focus]") return this.initial;
      if (selector.startsWith(":disabled")) return this.disabled || this.hiddenInput;
      return true;
    }
    closest(selector: string): FocusElement | null {
      for (let element: FocusElement | null = this; element; element = element.parentElement) {
        if (selector.startsWith("[hidden]") ? element.hidden || element.inert || element.ariaHidden : element.modal) return element;
      }
      return null;
    }
    querySelectorAll() {
      const collect = (element: FocusElement): FocusElement[] => element.children.flatMap((child) => [child, ...collect(child)]);
      return collect(this).filter((element) => !element.modal);
    }
  }
  document.body = new FocusElement();
  document.body.tabIndex = -1;
  document.documentElement = new FocusElement();
  document.documentElement.tabIndex = -1;
  document.activeElement = document.body;
  const node = () => new FocusElement();
  const modal = (layer = 60) => {
    const result = document.body!.add(node());
    result.modal = true;
    result.tabIndex = -1;
    result.style.zIndex = String(layer);
    return result;
  };
  return { document, node, modal };
}
const element = (value: unknown) => value as HTMLElement;

describe("modal focus restoration", () => {
  it("moves from a removed final draft opener to Keep working in the surviving modal", () => {
    const { document, node, modal } = focusFixture();
    const drafts = modal();
    const keepWorking = drafts.add(node());
    keepWorking.initial = true;
    const discardedRowButton = drafts.add(node());
    const confirm = modal();
    discardedRowButton.isConnected = false;
    confirm.isConnected = false;
    document.activeElement = document.body;
    restoreDialogFocus(element(confirm), element(discardedRowButton), [element(drafts)]);
    expect(document.activeElement).toBe(keepWorking);
    expect(discardedRowButton.focus).not.toHaveBeenCalled();
  });

  it("returns to an existing visible opener, but never behind another surviving modal", () => {
    const { document, node, modal } = focusFixture();
    const opener = document.body!.add(node());
    const closing = modal();
    restoreDialogFocus(element(closing), element(opener), []);
    expect(document.activeElement).toBe(opener);
    const survivor = modal();
    const initial = survivor.add(node());
    initial.initial = true;
    document.activeElement = document.body;
    restoreDialogFocus(element(closing), element(opener), [element(survivor)]);
    expect(document.activeElement).toBe(initial);
    expect(opener.focus).toHaveBeenCalledOnce();
  });

  it("preserves focus deliberately moved to another visible control during commit", () => {
    const { document, node, modal } = focusFixture();
    const opener = document.body!.add(node());
    const movedTo = document.body!.add(node());
    const closing = modal();
    document.activeElement = movedTo;
    restoreDialogFocus(element(closing), element(opener), []);
    expect(document.activeElement).toBe(movedTo);
    expect(opener.focus).not.toHaveBeenCalled();
  });

  it("resolves the replay launcher after the route commit and reopens only its disclosure", () => {
    const { document, node, modal } = focusFixture();
    const original = document.body!.add(node());
    original.isConnected = false;
    const disclosure = document.body!.add(node());
    disclosure.tagName = "DETAILS";
    const replacement = disclosure.add(node());
    const unrelatedDisclosure = document.body!.add(node());
    unrelatedDisclosure.tagName = "DETAILS";
    const closing = modal();
    let mountedReplacement: HTMLElement | null = null;
    const resolve = vi.fn(() => replayFocusTarget(element(original), mountedReplacement));
    // The ref is filled by the restored screen, after the tour was opened.
    mountedReplacement = element(replacement);
    restoreDialogFocus(element(closing), resolve, []);
    expect(document.activeElement).toBe(replacement);
    expect(disclosure.open).toBe(true);
    expect(unrelatedDisclosure.open).toBe(false);
    expect(document.querySelectorAll).not.toHaveBeenCalled();
    expect(original.focus).not.toHaveBeenCalled();
  });

  it("does not resolve or open a replay disclosure when another control already took focus", () => {
    const { document, node, modal } = focusFixture();
    const movedTo = document.body!.add(node());
    document.activeElement = movedTo;
    const resolve = vi.fn(() => null);
    restoreDialogFocus(element(modal()), resolve, []);
    expect(resolve).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(movedTo);
  });

  it("rejects body and unregistered role impostors, and excludes the closing dialog", () => {
    const { document, node, modal } = focusFixture();
    const survivor = modal();
    const initial = survivor.add(node());
    const closing = modal(100);
    const impostor = modal(9000);
    const impostorButton = impostor.add(node());
    document.body!.tabIndex = 0;
    expect(canReceiveDialogFocus(element(document.body))).toBe(false);
    restoreDialogFocus(element(closing), element(document.body), [element(survivor), element(closing)]);
    expect(document.activeElement).toBe(initial);
    expect(impostorButton.focus).not.toHaveBeenCalled();
    expect(document.querySelectorAll).not.toHaveBeenCalled();
  });

  it("chooses the visible topmost registered layer, then the newest sibling, then nested child", () => {
    const { modal } = focusFixture();
    const learning = modal(1210);
    const settings = modal(60);
    expect(topmostDialog([element(learning), element(settings)])).toBe(learning);
    learning.style.display = "none";
    expect(topmostDialog([element(learning), element(settings)])).toBe(settings);
    const newest = modal(60);
    expect(topmostDialog([element(settings), element(newest)])).toBe(newest);
    settings.add(newest);
    expect(topmostDialog([element(newest), element(settings)])).toBe(newest);
  });

  it("skips disabled, hidden/inert/aria-hidden and CSS-invisible focus targets", () => {
    const { node, modal } = focusFixture();
    const dialog = modal();
    const invalid = Array.from({ length: 9 }, () => dialog.add(node()));
    invalid[0].initial = true;
    invalid[0].disabled = true;
    invalid[1].hidden = true;
    invalid[2].inert = true;
    invalid[3].ariaHidden = true;
    invalid[4].style.display = "none";
    invalid[5].style.visibility = "hidden";
    invalid[6].style.opacity = "0";
    invalid[7].hasLayout = false;
    invalid[8].hiddenInput = true;
    const visible = dialog.add(node());
    expect(dialogFocusableElements(element(dialog))).toEqual([visible]);
    focusDialogInitialControl(element(dialog));
    expect(visible.focus).toHaveBeenCalledOnce();
    for (const control of invalid) expect(control.focus).not.toHaveBeenCalled();
    dialog.style.opacity = "0";
    expect(dialogFocusableElements(element(dialog))).toEqual([]);
  });

  it("does not include nested modal controls in the parent Tab loop and handles an empty modal", () => {
    const { node, modal } = focusFixture();
    const outer = modal();
    const ownControl = outer.add(node());
    const inner = outer.add(modal());
    inner.add(node());
    expect(dialogFocusableElements(element(outer))).toEqual([ownControl]);
    const empty = modal();
    focusDialogInitialControl(element(empty));
    expect(empty.tabIndex).toBe(-1);
    expect(empty.focus).toHaveBeenCalledOnce();
  });

  it("reaches a closed disclosure's summary but never the controls hidden inside it", () => {
    expect(DIALOG_FOCUSABLE_SELECTOR.split(", ")).toContain("summary");
    const { node, modal } = focusFixture();
    const dialog = modal();
    const before = dialog.add(node());
    const details = dialog.add(node());
    details.tagName = "DETAILS";
    details.tabIndex = -1;
    const summary = details.add(node());
    summary.tagName = "SUMMARY";
    const hiddenButton = details.add(node());
    const after = dialog.add(node());
    expect(dialogFocusableElements(element(dialog))).toEqual([before, summary, after]);
    details.open = true;
    expect(dialogFocusableElements(element(dialog))).toEqual([before, summary, hiddenButton, after]);
  });

  it("skips a Tab candidate that refuses focus instead of getting stuck", () => {
    const { document, node, modal } = focusFixture();
    const dialog = modal();
    const [first, stubborn, last] = [dialog.add(node()), dialog.add(node()), dialog.add(node())];
    stubborn.focus.mockImplementation(() => {});
    first.focus();
    expect(moveDialogFocus([first, stubborn, last].map(element), element(first), false)).toBe(true);
    expect(document.activeElement).toBe(last);
    expect(moveDialogFocus([first, stubborn, last].map(element), element(last), true)).toBe(true);
    expect(document.activeElement).toBe(first);
    expect(moveDialogFocus([stubborn].map(element), null, false)).toBe(false);
  });

  it("wires post-commit restoration and traps project unlocking with a safe initial action", () => {
    const hook = readFileSync(new URL("../useDialogFocusTrap.ts", import.meta.url), "utf8") as string;
    const unlock = readFileSync(new URL("../views/project-center/ChangeAccessDialog.tsx", import.meta.url), "utf8") as string;
    expect(hook).toContain("queueMicrotask");
    expect(hook).toContain("if (!mountedDialogs.includes(dialog)) restoreDialogFocus");
    expect(hook).toContain("event.stopPropagation()");
    expect(unlock).toContain("useDialogFocusTrap(onCancel)");
    expect(unlock).toContain("onKeyDown={onDialogKeyDown}");
    const html = renderToStaticMarkup(createElement(ChangeAccessDialog, { projectName: "Demo", onCancel: vi.fn(), onUnlock: vi.fn() }));
    expect(html).toMatch(/<button data-dialog-initial-focus="true"[^>]*>Keep editing off<\/button>/);
    expect(html).toMatch(/class="primary-button"[^>]*disabled/);
  });
});

/** A window with the panes that can hold a page, each one switchable on and off. */
function pageFixture(present: string[]) {
  const visible = { display: "block", visibility: "visible", opacity: "1", contentVisibility: "visible" };
  const document = {
    activeElement: null as unknown,
    defaultView: { getComputedStyle: () => visible },
    querySelector: (selector: string) => panes.get(selector) ?? null
  };
  const pane = (selector: string) => {
    const attributes = new Map<string, string>();
    const listeners = new Map<string, () => void>();
    return {
      selector,
      ownerDocument: document,
      parentElement: null,
      isConnected: true,
      shown: true,
      refusesFocus: false,
      attributes,
      closest: () => null,
      getClientRects() { return this.shown ? [{}] : []; },
      hasAttribute: (name: string) => attributes.has(name),
      setAttribute: (name: string, value: string) => { attributes.set(name, value); },
      removeAttribute: (name: string) => { attributes.delete(name); },
      addEventListener: (type: string, listener: () => void) => { listeners.set(type, listener); },
      focus() { if (!this.refusesFocus) document.activeElement = this; },
      blur() { document.activeElement = null; const listener = listeners.get("blur"); listeners.delete("blur"); listener?.(); }
    };
  };
  const panes = new Map(present.map((selector) => [selector, pane(selector)]));
  return { document: document as unknown as Document, panes };
}

describe("keyboard focus at the start of the page", () => {
  const viewer = ".viewer-surface";
  const center = ".workspace > .center-pane";
  const tool = ".workspace > .right-pane";

  it("picks the Viewer, then a project's middle pane, then the tool pane, and skips one that is not shown", () => {
    const all = pageFixture([viewer, center, tool]);
    expect(pageContentPane(all.document)).toBe(all.panes.get(viewer));
    all.panes.get(viewer)!.shown = false;
    expect(pageContentPane(all.document)).toBe(all.panes.get(center));
    const toolOnly = pageFixture([tool]);
    expect(pageContentPane(toolOnly.document)).toBe(toolOnly.panes.get(tool));
    expect(pageContentPane(pageFixture([]).document)).toBeNull();
  });

  it("focuses the pane, and leaves it an ordinary pane once focus moves on", () => {
    const page = pageFixture([center]);
    const pane = page.panes.get(center)!;
    expect(focusPageContent(page.document)).toBe(true);
    expect(page.document.activeElement).toBe(pane);
    expect(pane.attributes.get("tabindex")).toBe("-1");
    expect(pane.attributes.has("data-page-focus")).toBe(true);
    pane.blur();
    // A pane that stayed focusable would take focus on every click on empty space.
    expect([...pane.attributes.keys()]).toEqual([]);
  });

  it("keeps a tabindex the pane already had", () => {
    const page = pageFixture([tool]);
    const pane = page.panes.get(tool)!;
    pane.setAttribute("tabindex", "0");
    expect(focusPageContent(page.document)).toBe(true);
    pane.blur();
    expect([...pane.attributes.entries()]).toEqual([["tabindex", "0"]]);
  });

  it("says so, and changes nothing, when there is no page or the pane refuses focus", () => {
    expect(focusPageContent(pageFixture([]).document)).toBe(false);
    const page = pageFixture([center]);
    const pane = page.panes.get(center)!;
    pane.refusesFocus = true;
    expect(focusPageContent(page.document)).toBe(false);
    expect([...pane.attributes.keys()]).toEqual([]);
  });

  it("moves focus to the destination page even when Commands returned focus to a persistent topbar or sidebar opener", () => {
    const body = {} as Element;
    const commandsButton = {} as Element;
    const searchInput = {} as Element;
    expect(shouldFocusPageAfterPalette(body, body, commandsButton, false)).toBe(true);
    expect(shouldFocusPageAfterPalette(null, body, commandsButton, false)).toBe(true);
    expect(shouldFocusPageAfterPalette(commandsButton, body, commandsButton, true)).toBe(true);
    // In-place actions keep focus on the opener; commands that moved focus to a new dialog or input keep it there.
    expect(shouldFocusPageAfterPalette(commandsButton, body, commandsButton, false)).toBe(false);
    expect(shouldFocusPageAfterPalette(searchInput, body, commandsButton, true)).toBe(false);
  });
});
