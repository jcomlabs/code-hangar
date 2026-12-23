import { describe, expect, it } from "vitest";

import { markGuideTarget, placeGuideCoach, sameGuideCoachPlacement } from "../guideCoachPlacement";

const viewport = { width: 1280, height: 800 };
const card = { width: 410, height: 600 };

describe("the guide card keeps clear of the section a step shows", () => {
  it("stays at the bottom right when nothing is highlighted or nothing is in the way", () => {
    expect(placeGuideCoach(card, null, viewport)).toBeNull();
    // A heading on the left half never meets the card on the right.
    expect(placeGuideCoach(card, { left: 260, top: 160, right: 760, bottom: 200 }, viewport)).toBeNull();
  });

  it("moves below the highlighted heading when the card would cover it and its \"?\"", () => {
    // Settings › AI assistance: "Connect a supported AI app" with its "?" at the right edge.
    const target = { left: 260, top: 160, right: 1240, bottom: 240 };
    const placed = placeGuideCoach(card, target, viewport);
    expect(placed).toEqual({ left: 850, top: 252, maxHeight: 536 });
    expect(placed!.top).toBeGreaterThan(target.bottom);
  });

  it("goes beside or above the heading when there's no room below it, and never off screen", () => {
    const low = { left: 700, top: 560, right: 1240, bottom: 760 };
    const beside = placeGuideCoach(card, low, viewport);
    expect(beside).not.toBeNull();
    expect(beside!.left + card.width).toBeLessThanOrEqual(low.left);
    const wide = { left: 20, top: 560, right: 1260, bottom: 760 };
    const above = placeGuideCoach(card, wide, viewport);
    expect(above).not.toBeNull();
    expect(above!.top + above!.maxHeight).toBeLessThanOrEqual(wide.top);
    expect(above!.top).toBeGreaterThanOrEqual(12);
  });

  it("compares placements by whole pixels and ignores elements without a document", () => {
    expect(sameGuideCoachPlacement(null, null)).toBe(true);
    expect(sameGuideCoachPlacement({ left: 1.2, top: 2, maxHeight: 3 }, { left: 1.4, top: 2, maxHeight: 3 })).toBe(true);
    expect(sameGuideCoachPlacement({ left: 1, top: 2, maxHeight: 3 }, null)).toBe(false);
    expect(() => markGuideTarget({} as HTMLElement)).not.toThrow();
  });
});
