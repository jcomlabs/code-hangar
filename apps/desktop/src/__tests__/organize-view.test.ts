import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import {
  ORGANIZE_MODEL_FILE_PREVIEW,
  organizeDisclosureItems,
  organizeInventoryFingerprint,
  organizeModelConfidenceLabel,
  organizeModelResultCounts,
  organizeProjectReviewSummary,
  organizeProjectReviewReason,
  splitProjectsForLocationReview
} from "../views/organize-helpers";
import { confidenceWord } from "../ui";
import { ModelSearchSummary } from "../views/OrganizeView";

describe("Organize project location review", () => {
  it("flags only projects without project docs, in plain words", () => {
    expect(organizeProjectReviewReason({ contextCount: 0, isCurrent: false })).toBe("no project docs, and no AI app lists it as recent");
    expect(organizeProjectReviewReason({ contextCount: 0, isCurrent: true })).toBe("no project docs");
    expect(organizeProjectReviewReason({ contextCount: 2, isCurrent: false })).toBeNull();
  });

  it("never calls a model file with no known links Sure", () => {
    // The same words as Files with no known links (ui.tsx confidenceWord, "hint").
    expect(organizeModelConfidenceLabel("High")).toBe("no known links: Very likely");
    expect(organizeModelConfidenceLabel("Medium")).toBe("no known links: Very likely");
    expect(organizeModelConfidenceLabel("Low")).toBe("no known links: Maybe");
    expect(organizeModelConfidenceLabel(undefined)).toBe("no known links: Can't tell");
    for (const value of ["High", "Medium", "Low", undefined]) {
      expect(organizeModelConfidenceLabel(value)).toBe(`no known links: ${confidenceWord(value, "hint")}`);
    }
    for (const value of ["High", "Medium", "Low", "", null]) {
      expect(organizeModelConfidenceLabel(value).toLowerCase()).not.toContain("sure");
    }
  });

  it("splits location groups into review-first and mapped projects without dropping rows", () => {
    const review = { contextCount: 0, isCurrent: false, name: "Needs review" };
    const mapped = { contextCount: 3, isCurrent: false, name: "Mapped" };
    const grouped = splitProjectsForLocationReview([mapped, review]);

    expect(grouped.needsReview).toEqual([review]);
    expect(grouped.mapped).toEqual([mapped]);
    expect([...grouped.needsReview, ...grouped.mapped]).toEqual([review, mapped]);
  });

  it("summarizes real project progress without counting hidden demos", () => {
    const summary = organizeProjectReviewSummary([
      { source: "scan", contextCount: 3, isCurrent: false },
      { source: "scan", contextCount: 0, isCurrent: false },
      { source: "scan", contextCount: 1, isCurrent: true },
      { source: "fixture", contextCount: 0, isCurrent: false }
    ]);

    expect(summary).toEqual({ total: 3, mapped: 2, needsReview: 1, progress: 67 });
  });

  it("keeps large model locations compact until the user asks for every row", () => {
    const items = Array.from({ length: 25 }, (_, index) => index + 1);

    expect(organizeDisclosureItems(items, false, ORGANIZE_MODEL_FILE_PREVIEW)).toEqual(items.slice(0, 8));
    expect(organizeDisclosureItems(items, true, ORGANIZE_MODEL_FILE_PREVIEW)).toEqual(items);
  });

  it("distinguishes the returned model preview from the full candidate count", () => {
    const result = {
      candidates: Array.from({ length: 1000 }, (_, nodeId) => ({ nodeId })),
      total: 5000
    };

    expect(organizeModelResultCounts(result)).toEqual({ shown: 1000, total: 5000, limited: true });
    expect(organizeModelResultCounts({ candidates: result.candidates, total: 10 })).toEqual({
      shown: 1000,
      total: 1000,
      limited: false
    });
  });

  it("counts possible duplicate sets without predicting how much space the candidates would free", () => {
    const candidates = ["alpha.safetensors", "beta.safetensors"].map((file, index) => ({
      nodeId: index + 1, projectId: 1, projectName: "OrbitTwin", path: file, displayName: file,
      confidence: "Medium", reason: "No known links", physicalBytes: 256 * 1024, footprintPartial: false
    }));
    const summary = (duplicateSets: number) => renderToStaticMarkup(createElement(ModelSearchSummary, {
      models: { candidates, total: 2 }, folderCount: 1, duplicateSets
    })).replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
    expect(summary(1)).toBe("2 model files with no known links · 1 folder 512.0 KB in the files shown 1 set of possible duplicates");
    expect(summary(2)).toContain("2 sets of possible duplicates");
    expect(summary(0)).not.toContain("possible duplicates");
  });

  it("invalidates cached review results when the real inventory changes", () => {
    const base = [{ id: 7, path: "C:\\models", source: "scan", contextCount: 2, scanState: "scanned" as const }];
    const unchangedWithFixture = [
      ...base,
      { id: 99, path: "fixture", source: "fixture", contextCount: 0, scanState: "scanned" as const }
    ];
    const rescanned = [{ ...base[0], scanState: "outdated" as const }];

    expect(organizeInventoryFingerprint(unchangedWithFixture)).toBe(organizeInventoryFingerprint(base));
    expect(organizeInventoryFingerprint(rescanned)).not.toBe(organizeInventoryFingerprint(base));
  });
});
