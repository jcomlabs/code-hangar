import { markGuideTarget } from "./guideCoachPlacement";

/** A part of Settings › AI assistance that a guide, or the count of waiting
 * requests on Settings, can open. "keys" is the card for keys found in Windows
 * Credential Manager: a section, not a disclosure, shown only while such a key waits. */
export type LearningSection = "connected-apps" | "manual-tools" | "provider" | "second-opinion" | "keys";

interface FocusFrames {
  request: (callback: () => void) => number;
  cancel: (frame: number) => void;
}

/** The space left between a sticky header and what is scrolled to just below it. */
const REVEAL_GAP = 12;

/** How far down a sticky header reaches over the top of `element`'s scroll
 * area, in pixels; 0 when nothing sticky covers it. What is scrolled to the top
 * of that area sits under the header, so it has to stop this far below it.
 * The scroll area is the nearest ancestor that really scrolls up and down: a
 * section in between may say overflow auto only to scroll sideways. */
export function stickyHeaderCover(element: HTMLElement, styleOf: (node: Element) => CSSStyleDeclaration): number {
  let area = element.parentElement;
  while (area && !(/(auto|scroll)/.test(styleOf(area).overflowY) && area.scrollHeight > area.clientHeight)) area = area.parentElement;
  if (!area) return 0;
  let cover = 0;
  for (const child of Array.from(area.children)) {
    if (child.contains(element)) continue;
    const style = styleOf(child);
    // Only a header that sticks to the top covers it; a sticky footer doesn't.
    if (style.position !== "sticky" || style.top === "auto") continue;
    cover = Math.max(cover, (Number.parseFloat(style.top) || 0) + child.getBoundingClientRect().height);
  }
  return cover;
}

const pageStyleOf = typeof window !== "undefined" && typeof window.getComputedStyle === "function"
  ? (node: Element) => window.getComputedStyle(node)
  : null;

/** Scroll `element` to the top of its scroll area, but below a sticky header
 * there: Settings keeps its title and tabs on top, and scrolling a section to
 * the very top hid its heading, the thing just focused, under them. */
export function revealBelowStickyHeader(element: HTMLElement, styleOf = pageStyleOf) {
  if (styleOf) {
    const cover = stickyHeaderCover(element, styleOf);
    element.style.scrollMarginTop = cover > 0 ? `${Math.ceil(cover) + REVEAL_GAP}px` : "";
  }
  element.scrollIntoView({ block: "start", behavior: "auto" });
}

/** Attach refs survive a lazy route's initial Suspense fallback. A new request
 * gets new refs, so React detaches/cancels the old request before attaching it. */
export function createLearningSectionRefs(
  section: LearningSection | null,
  onShown: () => void,
  frames: FocusFrames = {
    request: (callback) => requestAnimationFrame(callback),
    cancel: (frame) => cancelAnimationFrame(frame)
  },
  reveal: (element: HTMLElement) => void = revealBelowStickyHeader
) {
  let target: HTMLElement | null = null;
  let frame: number | null = null;
  const attach = (candidate: LearningSection, element: HTMLElement | null) => {
    if (candidate !== section) return;
    if (frame !== null) frames.cancel(frame);
    frame = null;
    target = element;
    if (!element) return;
    let ancestor = element.parentElement?.closest("details");
    while (ancestor) {
      ancestor.open = true;
      ancestor = ancestor.parentElement?.closest("details") ?? null;
    }
    // A disclosure opens; the keys card is a plain section and has nothing to open.
    if ("open" in element) (element as HTMLDetailsElement).open = true;
    frame = frames.request(() => {
      frame = null;
      // A request may be superseded, or its route unmounted, before the frame.
      if (target !== element || !element.isConnected) return;
      reveal(element);
      // A disclosure's heading takes the focus; a section without one takes it itself.
      ("open" in element ? element.querySelector("summary") ?? element : element).focus({ preventScroll: true });
      // The guide card keeps clear of the section it just showed (guideCoachPlacement.ts).
      markGuideTarget(element);
      onShown();
    });
  };
  return {
    connectedApps: (element: HTMLDetailsElement | null) => attach("connected-apps", element),
    manualTools: (element: HTMLDetailsElement | null) => attach("manual-tools", element),
    provider: (element: HTMLDetailsElement | null) => attach("provider", element),
    secondOpinion: (element: HTMLElement | null) => attach("second-opinion", element),
    keys: (element: HTMLElement | null) => attach("keys", element)
  };
}
