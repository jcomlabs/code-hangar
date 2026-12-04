import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { TextEditReviewError } from "../views/project-center/PreviewPane";
import { LEARNING_TUTORIALS, learningStepText } from "../views/LearningCenter";

describe("text edit conflict recovery instructions", () => {
  it("explains preservation, comparison and a fresh review without claiming a merge", () => {
    const html = renderToStaticMarkup(<TextEditReviewError message="Change review stopped: the file changed on disk. Reload it before reviewing your draft." />);
    expect(html).toContain('role="alert"');
    for (const text of ["Copy text", "Source", "Reloading doesn&#x27;t replace your unsaved changes", "Discard changes", "Review change again", "Nothing was saved", "doesn&#x27;t merge the two versions"]) expect(html).toContain(text);
    // The backend sentence is still matched exactly, but a plain headline is shown instead.
    expect(html).toContain("This file changed on disk after you started editing.");
    expect(html).not.toContain("reviewing your draft");
  });
  it("does not prescribe conflict recovery for unrelated failures", () => {
    const html = renderToStaticMarkup(<TextEditReviewError message="Permission denied" />);
    expect(html).toContain("Permission denied");
    expect(html).not.toContain("Discard changes");
    expect(html).not.toContain("Copy text");
  });
  it("teaches the same distinction between disk text and an existing draft", () => {
    const guide = LEARNING_TUTORIALS.find((tutorial) => tutorial.id === "files-and-editing")!;
    const text = guide.steps.map(learningStepText).join(" ");
    // The guide names the same Copy text and Discard changes steps the error shows.
    expect(text).toContain("Copy text");
    expect(text).toContain("Discard changes");
    expect(text).toContain("it doesn't merge the two versions");
    expect(text).toContain("nothing is saved");
    expect(text).toContain("Reload values");
  });
});
