export const DIALOG_FOCUSABLE_SELECTOR = [
  "button:not(:disabled)",
  "input:not(:disabled)",
  "select:not(:disabled)",
  "textarea:not(:disabled)",
  "a[href]",
  "summary",
  '[tabindex]:not([tabindex="-1"])'
].join(", ");

export const DIALOG_INITIAL_FOCUS_SELECTOR = "[data-dialog-initial-focus]";

/** Layout-aware checks are shared by initial focus, Tab and restoration. An
 * invisible initial-focus marker must not strand the keyboard behind a dialog. */
export function isDialogElementVisible(element: HTMLElement): boolean {
  if (!element.isConnected || element.closest('[hidden], [inert], [aria-hidden="true"]') || element.getClientRects().length === 0) return false;
  const view = element.ownerDocument.defaultView;
  for (let current: HTMLElement | null = element; current; current = current.parentElement) {
    const style = view?.getComputedStyle(current);
    if (style?.display === "none" || style?.visibility === "hidden" || style?.visibility === "collapse" || style?.opacity === "0" || style?.contentVisibility === "hidden") return false;
  }
  return true;
}

export function canReceiveDialogFocus(element: HTMLElement): boolean {
  const document = element.ownerDocument;
  return element !== document.body && element !== document.documentElement
    && !element.matches(':disabled, input[type="hidden"]')
    && (element.tabIndex >= 0 || element.hasAttribute("tabindex"))
    && isDialogElementVisible(element);
}

/** A closed <details> shows only its own (first) summary; everything else inside is hidden. */
export function isHiddenInClosedDetails(element: HTMLElement): boolean {
  for (let child = element, parent = element.parentElement; parent; child = parent, parent = parent.parentElement) {
    if (parent.tagName !== "DETAILS" || (parent as HTMLDetailsElement).open) continue;
    const ownSummary = Array.from(parent.children).find((candidate) => candidate.tagName === "SUMMARY");
    if (child !== ownSummary) return true;
  }
  return false;
}

export function dialogFocusableElements(dialog: HTMLElement): HTMLElement[] {
  return Array.from(dialog.querySelectorAll<HTMLElement>(DIALOG_FOCUSABLE_SELECTOR))
    .filter((element) => element.tabIndex >= 0 && canReceiveDialogFocus(element)
      && !isHiddenInClosedDetails(element)
      && element.closest('[role="dialog"][aria-modal="true"]') === dialog);
}

/** Tab/Shift+Tab inside a dialog. A candidate that refuses focus is skipped,
 * so one stuck control can never strand the keyboard. Returns whether focus moved. */
export function moveDialogFocus(focusable: readonly HTMLElement[], active: Element | null, reverse: boolean): boolean {
  let index = focusable.indexOf(active as HTMLElement);
  for (let attempt = 0; attempt < focusable.length; attempt += 1) {
    index = nextDialogFocusIndex(focusable.length, index, reverse);
    const candidate = focusable[index];
    candidate.focus();
    if (candidate.ownerDocument.activeElement === candidate) return true;
  }
  return false;
}

export function focusDialogInitialControl(dialog: HTMLElement): void {
  if (!isDialogElementVisible(dialog)) return;
  const controls = dialogFocusableElements(dialog);
  const initial = controls.find((control) => control.matches(DIALOG_INITIAL_FOCUS_SELECTOR)) ?? controls[0];
  if (initial) initial.focus({ preventScroll: true });
  else { dialog.tabIndex = -1; dialog.focus({ preventScroll: true }); }
}

/** Only registered application dialogs are candidates, never arbitrary content
 * with a role attribute. The overlay's CSS layer wins; DOM/mount order breaks ties. */
export function topmostDialog(dialogs: readonly HTMLElement[]): HTMLElement | null {
  let topmost: HTMLElement | null = null;
  let highestLayer = -Infinity;
  for (const dialog of dialogs) {
    if (!isDialogElementVisible(dialog)) continue;
    let layer = 0;
    for (let element: HTMLElement | null = dialog; element; element = element.parentElement) {
      const zIndex = Number.parseInt(element.ownerDocument.defaultView?.getComputedStyle(element).zIndex ?? "", 10);
      if (Number.isFinite(zIndex)) layer = Math.max(layer, zIndex);
    }
    if (layer > highestLayer || (layer === highestLayer && (!topmost || !dialog.contains(topmost)))) { highestLayer = layer; topmost = dialog; }
  }
  return topmost;
}

/** Run after the closing commit: its opener may disappear in that same commit.
 * Preserve meaningful focus already moved elsewhere, including a new dialog. */
export type DialogReturnFocus = HTMLElement | null | (() => HTMLElement | null);

/** Replay launchers are registered React refs, not selectors in rendered content.
 * A restored Appearance view may also need its original disclosure reopened. */
export function replayFocusTarget(original: HTMLElement | null, replacement: HTMLElement | null): HTMLElement | null {
  const target = original?.isConnected ? original : replacement;
  if (!target?.isConnected) return null;
  for (let parent = target.parentElement; parent; parent = parent.parentElement) {
    if (parent.tagName === "DETAILS") (parent as HTMLDetailsElement).open = true;
  }
  return target;
}

export function restoreDialogFocus(closingDialog: HTMLElement, returnFocus: DialogReturnFocus, survivingDialogs: readonly HTMLElement[]): void {
  const document = closingDialog.ownerDocument;
  const active = document.activeElement as HTMLElement | null;
  if (active && active !== document.body && active !== document.documentElement && active.isConnected
    && !closingDialog.contains(active) && isDialogElementVisible(active)) return;
  const surviving = topmostDialog(survivingDialogs.filter((dialog) => dialog !== closingDialog));
  const opener = typeof returnFocus === "function" ? returnFocus() : returnFocus;
  if (opener && canReceiveDialogFocus(opener) && (!surviving || surviving.contains(opener))) opener.focus({ preventScroll: true });
  else if (surviving) focusDialogInitialControl(surviving);
}

export function nextDialogFocusIndex(
  focusableCount: number,
  currentIndex: number,
  reverse: boolean
): number {
  if (focusableCount <= 0) return -1;
  if (reverse) return currentIndex <= 0 ? focusableCount - 1 : currentIndex - 1;
  return currentIndex < 0 || currentIndex >= focusableCount - 1 ? 0 : currentIndex + 1;
}

/** The panes that can hold the page, in the order they win: the Viewer when it is
 * open, the middle pane of a project, the tool pane of every other page. */
const PAGE_CONTENT_SELECTORS = [".viewer-surface", ".workspace > .center-pane", ".workspace > .right-pane"];

export function pageContentPane(document: Document): HTMLElement | null {
  for (const selector of PAGE_CONTENT_SELECTORS) {
    const pane = document.querySelector<HTMLElement>(selector);
    if (pane && isDialogElementVisible(pane)) return pane;
  }
  return null;
}

export function shouldFocusPageAfterPalette(
  active: Element | null,
  body: Element | null,
  opener: Element | null,
  movesToPage: boolean
): boolean {
  if (!active || active === body) return true;
  return movesToPage && opener !== null && active === opener;
}

/** Puts keyboard focus at the start of the page's content, so the next Tab reaches
 * its first control instead of the top bar and the whole sidebar. The pane can take
 * focus only for as long as it holds it: once focus moves on it is an ordinary pane
 * again, and a click on empty space in it does not start focusing it. */
export function focusPageContent(document: Document = globalThis.document): boolean {
  const pane = pageContentPane(document);
  if (!pane) return false;
  const madeFocusable = !pane.hasAttribute("tabindex");
  if (madeFocusable) pane.setAttribute("tabindex", "-1");
  pane.setAttribute("data-page-focus", "");
  const release = () => {
    if (madeFocusable) pane.removeAttribute("tabindex");
    pane.removeAttribute("data-page-focus");
  };
  pane.focus({ preventScroll: true });
  if (document.activeElement !== pane) {
    release();
    return false;
  }
  pane.addEventListener("blur", release, { once: true });
  return true;
}
