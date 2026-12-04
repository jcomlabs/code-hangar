/**
 * Where the guide card goes while you try a step ("Show this step"). It sits at
 * the bottom right by default, but a step that highlights a section (Settings ›
 * AI assistance) must not be hidden under it, "?" included, so the card moves
 * below, beside or above that section instead.
 */

/** Marks the section a guide step just showed, so the guide card can keep clear of it. */
export const GUIDE_TARGET_ATTRIBUTE = "data-guide-target";

/**
 * Marks controls a guide step talks about that must stay reachable while the card
 * is open, such as Settings › Appearance's Text size buttons (first-use review,
 * 27 Nov 2026: the docked card covered "Large" and "Extra large"). Unlike a marked
 * section, the whole element is kept clear, and a marked section wins.
 */
export const GUIDE_KEEP_CLEAR_ATTRIBUTE = "data-guide-keep-clear";

/** The area the card keeps clear of: the marked section's heading, otherwise the first visible keep-clear element whole. */
export function guideAvoidRect(doc: Document): GuideRect | null {
  const marked = doc.querySelector<HTMLElement>(`[${GUIDE_TARGET_ATTRIBUTE}]`);
  if (marked) return guideTargetRect(marked);
  for (const element of Array.from(doc.querySelectorAll<HTMLElement>(`[${GUIDE_KEEP_CLEAR_ATTRIBUTE}]`))) {
    const rect = element.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
  }
  return null;
}

export interface GuideRect {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface GuideCoachPlacement {
  left: number;
  top: number;
  maxHeight: number;
}

/** The card's place when nothing is in the way (styles.css .learning-dialog.learning-coach). */
export const GUIDE_COACH_HOME = { right: 20, bottom: 48 } as const;
/** The card's width and height limits (the same rule). */
export const GUIDE_COACH_MAX_WIDTH = 410;
export const GUIDE_COACH_MAX_HEIGHT = 620;

const EDGE = 12;
const GAP = 12;
/** Shorter than this, the card's text is too cramped to read; it scrolls inside above this. */
const MIN_READABLE_HEIGHT = 220;

export function clearGuideTarget(doc: Document) {
  for (const element of Array.from(doc.querySelectorAll(`[${GUIDE_TARGET_ATTRIBUTE}]`))) element.removeAttribute(GUIDE_TARGET_ATTRIBUTE);
}

export function markGuideTarget(element: HTMLElement) {
  const doc = element.ownerDocument;
  if (!doc || typeof element.setAttribute !== "function") return;
  clearGuideTarget(doc);
  element.setAttribute(GUIDE_TARGET_ATTRIBUTE, "");
}

/**
 * The part of a highlighted section the card must not cover: its summary line
 * and its first heading, where the "?" sits. A whole open section can fill the
 * screen, so it isn't used unless it has neither.
 */
export function guideTargetRect(element: HTMLElement): GuideRect | null {
  const parts = [element.querySelector("summary"), element.querySelector(".section-title, h2, h3")]
    .filter((part): part is Element => part !== null)
    .map((part) => part.getBoundingClientRect())
    .filter((rect) => rect.width > 0 && rect.height > 0);
  const rects = parts.length ? parts : [element.getBoundingClientRect()].filter((rect) => rect.width > 0 && rect.height > 0);
  if (!rects.length) return null;
  return {
    left: Math.min(...rects.map((rect) => rect.left)),
    top: Math.min(...rects.map((rect) => rect.top)),
    right: Math.max(...rects.map((rect) => rect.right)),
    bottom: Math.max(...rects.map((rect) => rect.bottom))
  };
}

function overlaps(left: number, top: number, width: number, height: number, target: GuideRect) {
  return left < target.right && left + width > target.left && top < target.bottom && top + height > target.top;
}

/**
 * Null keeps the card at home (bottom right). Otherwise the card goes, in this
 * order: below the target, beside it (left, then right), or above it, shortened
 * to the room there; it scrolls inside when shortened. If nothing fits it stays
 * at home, so it is never pushed off screen.
 */
export function placeGuideCoach(
  card: { width: number; height: number },
  target: GuideRect | null,
  viewport: { width: number; height: number }
): GuideCoachPlacement | null {
  if (!target) return null;
  const homeLeft = Math.max(EDGE, viewport.width - GUIDE_COACH_HOME.right - card.width);
  const homeTop = Math.max(EDGE, viewport.height - GUIDE_COACH_HOME.bottom - card.height);
  if (!overlaps(homeLeft, homeTop, card.width, card.height, target)) return null;
  const readable = Math.min(card.height, MIN_READABLE_HEIGHT);

  const belowTop = target.bottom + GAP;
  const belowRoom = viewport.height - EDGE - belowTop;
  if (belowRoom >= readable) return { left: homeLeft, top: belowTop, maxHeight: Math.min(card.height, belowRoom) };

  const sideHeight = Math.min(card.height, viewport.height - EDGE * 2);
  const sideTop = Math.max(EDGE, Math.min(homeTop, viewport.height - EDGE - sideHeight));
  const leftOfTarget = target.left - GAP - card.width;
  if (leftOfTarget >= EDGE) return { left: leftOfTarget, top: sideTop, maxHeight: sideHeight };
  const rightOfTarget = target.right + GAP;
  if (rightOfTarget + card.width <= viewport.width - EDGE) return { left: rightOfTarget, top: sideTop, maxHeight: sideHeight };

  const aboveRoom = target.top - GAP - EDGE;
  if (aboveRoom >= readable) {
    const height = Math.min(card.height, aboveRoom);
    return { left: homeLeft, top: target.top - GAP - height, maxHeight: height };
  }
  return null;
}

export function sameGuideCoachPlacement(a: GuideCoachPlacement | null, b: GuideCoachPlacement | null) {
  if (a === null || b === null) return a === b;
  return Math.round(a.left) === Math.round(b.left) && Math.round(a.top) === Math.round(b.top) && Math.round(a.maxHeight) === Math.round(b.maxHeight);
}
