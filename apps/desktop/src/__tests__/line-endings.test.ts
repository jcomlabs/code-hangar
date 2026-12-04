import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import { mixedLineEndingChange } from "../draftEditing";
import { countLineEndings, preserveDraftLineEndings, reduceFileDrafts } from "../fileDrafts";
import type { FileEditPreview, FilePreview } from "../types";
import { ChangeReviewDialog } from "../views/project-center/ChangeReviewDialog";
import { LineEndingChangeNotice, PreviewPane } from "../views/project-center/PreviewPane";

const original = "# Title\r\n\r\nOld\nEnd\r";
const draft = "# Title\n\nNew\nEnd\n";

describe("text draft line-ending fidelity", () => {
  it("counts CRLF as one separator without counting its CR or LF twice", () => {
    expect(countLineEndings(original)).toEqual({ crlf: 2, lf: 1, cr: 1 });
    expect(countLineEndings("No breaks")).toEqual({ crlf: 0, lf: 0, cr: 0 });
  });

  it("preserves uniform Windows CRLF, LF and legacy CR after textarea normalization", () => {
    for (const ending of ["\r\n", "\n", "\r"]) {
      const baseline = `first${ending}second${ending}`;
      const changed = preserveDraftLineEndings("first\nchanged\n\n", baseline);
      expect(changed).toBe(`first${ending}changed${ending}${ending}`);
      expect(preserveDraftLineEndings(changed, baseline)).toBe(changed);
      expect(mixedLineEndingChange(baseline, changed)).toBeNull();
    }
    expect(preserveDraftLineEndings("New\nline", "No original breaks")).toBe("New\nline");
  });

  it("keeps each unchanged line's ending in a mixed file, and still says when the endings change", () => {
    // FN-6: lines before and after the change keep their ending; a changed line
    // takes the ending the file uses most (CRLF on a tie).
    const mixed = "one\r\ntwo\r";
    // As many lines as before: each keeps its ending in place, and nothing is said.
    const edited = preserveDraftLineEndings("one\ntwo edited\n", mixed);
    expect(edited).toBe("one\r\ntwo edited\r");
    expect(mixedLineEndingChange(mixed, edited)).toBeNull();
    // A line added: the new lines take the ending the file uses most, and the notice says so.
    const changed = preserveDraftLineEndings("one\ntwo edited\nthree\n", mixed);
    expect(changed).toBe("one\r\ntwo edited\r\nthree\r\n");
    expect(mixedLineEndingChange(mixed, changed)).toEqual({
      before: { crlf: 1, lf: 0, cr: 1 },
      after: { crlf: 3, lf: 0, cr: 0 },
      resultingConvention: "CRLF"
    });
    // A line changed in place keeps its own ending.
    const kept = preserveDraftLineEndings("first\nSECOND\nthird\n", "first\r\nsecond\nthird\r\n");
    expect(kept).toBe("first\r\nSECOND\nthird\r\n");
    expect(preserveDraftLineEndings("first\nsecond\nthird\n", "first\r\nsecond\nthird\r\n")).toBe("first\r\nsecond\nthird\r\n");
  });

  it("reports exact counts when mixed endings are normalized and lines are added or deleted", () => {
    expect(mixedLineEndingChange(original, `${draft}extra\n`)).toEqual({
      before: { crlf: 2, lf: 1, cr: 1 },
      after: { crlf: 0, lf: 5, cr: 0 },
      resultingConvention: "LF"
    });
    expect(mixedLineEndingChange(original, "single line")).toEqual({
      before: { crlf: 2, lf: 1, cr: 1 },
      after: { crlf: 0, lf: 0, cr: 0 },
      resultingConvention: "none"
    });
  });

  it("detects reordered mixed separators even if their counts remain identical", () => {
    expect(mixedLineEndingChange("a\r\nb\n", "a\nb\r\n")).toEqual({
      before: { crlf: 1, lf: 1, cr: 0 },
      after: { crlf: 1, lf: 1, cr: 0 },
      resultingConvention: "mixed"
    });
    expect(mixedLineEndingChange(original, original)).toBeNull();
    expect(mixedLineEndingChange(original, original.replace("Old", "Edited"))).toBeNull();
  });

  it("preserves the original mixed baseline through the draft reducer and clears only after exact apply", () => {
    let state = reduceFileDrafts({}, { type: "open", file: { projectId: 1, nodeId: 2, displayName: "README.md", baseline: original } });
    state = reduceFileDrafts(state, { type: "change", key: "1:2", text: draft });
    expect(state["1:2"].baseline).toBe(original);
    // Same number of lines: every line keeps its ending (FN-6), so nothing changes there.
    expect(state["1:2"].text).toBe("# Title\r\n\r\nNew\nEnd\r");
    expect(mixedLineEndingChange(state["1:2"].baseline, state["1:2"].text)).toBeNull();
    state = reduceFileDrafts(state, { type: "applied", key: "1:2", text: draft });
    expect(mixedLineEndingChange(state["1:2"].baseline, state["1:2"].text)).toBeNull();
  });

  it("shows exact ending changes in the draft before review and keeps the simple text-draft label", () => {
    const preview: FilePreview = {
      nodeId: 2, projectId: 1, path: "fixture://README.md", displayPath: "README.md", displayName: "README.md",
      mode: "source", state: "ready", fileKind: "markdown", truncated: false, previewLimitBytes: 1000,
      wasRevealed: false, source: "Refreshed LF\nsource\n", headings: [], links: []
    };
    const onSave = vi.fn(async () => true);
    const html = renderToStaticMarkup(createElement(PreviewPane, {
      preview, editing: true, canReveal: false, onReveal: vi.fn(), onOpenProtectedSettings: vi.fn(),
      editor: { available: true, baseline: original, draft, dirty: true, saving: false, canUndo: false, onChange: vi.fn(), onRevert: vi.fn(), onUndo: vi.fn(), onSave }
    }));
    expect(html).toContain('aria-label="File text being edited"');
    expect(html).not.toContain("Advanced text change draft");
    expect(html).toContain("Line endings will also change");
    expect(html).toContain("Original: 2 CRLF (Windows), 1 LF, 1 CR (legacy). Your edit: 0 CRLF, 4 LF, 0 CR.");
    expect(html).toContain("kept while you move around Code Hangar");
    expect(html).toContain("not saved to disk");
    expect(html).toContain("Unsaved changes");
    expect(onSave).not.toHaveBeenCalled();
  });

  it("shows the same warning inside Apply review even when the line diff has no visible change", () => {
    const review: FileEditPreview = {
      nodeId: 2, projectId: 1, beforeHash: "before", afterHash: "after", addedLines: 0, removedLines: 0, hunks: [], diffTruncated: false,
      validation: { status: "passed", label: "Readable text", note: "Checked locally" },
      gitContext: { state: "clean", label: "Clean", note: "Read-only status", otherChangedFiles: 0 }
    };
    const html = renderToStaticMarkup(createElement(ChangeReviewDialog, {
      preview: review, fileName: "README.md", onClose: vi.fn(), onApply: vi.fn(),
      additionalNotice: createElement(LineEndingChangeNotice, { change: mixedLineEndingChange(original, draft)! })
    }));
    expect(html).toContain("The text of every line stays the same.");
    expect(html).toContain("The list of changed lines may not show them.");
    expect(html).toContain("Your edited text now uses LF for every line ending.");
    expect(html.indexOf("Save this change")).toBeGreaterThanOrEqual(0);
    expect(html.indexOf("Line endings will also change")).toBeLessThan(html.indexOf("Save this change"));
    expect(html).toMatch(/class="primary-button"[^>]*disabled/);
  });
});
