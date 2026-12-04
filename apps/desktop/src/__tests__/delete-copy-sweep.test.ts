// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { BEGINNER_HELP } from "../BeginnerHelp";
import { TOUR_STEP_COPY, TOUR_SELECTORS } from "../views/GuidedTour";
import { connectorGuidedTourStepCopy } from "../views/ConnectorGuidedTour";
import { LEARNING_TUTORIALS } from "../views/LearningCenter";
import { CONNECTOR_LEARNING_TUTORIALS } from "../views/ConnectorLearningCenter";

// Product contract: deleting happens in Review & clean
// too. These are the owner-approved lines, word for word. The help line was rewritten on
// 2026-09-25 because the owner found the first one (OLD_HELP_LINE) confusing.
const HELP_LINE = "Delete files in Review & clean to free up space. If you're not sure yet, move them to a recovery folder instead, then restore them or delete them later in Recovery.";
const OLD_HELP_LINE = "To free up space, delete files in Review & clean: back up then delete";
const TOUR_PLACES = "Review & clean: check what takes space and what removing it would affect. Recovery: get back files you moved or backed up, and see everything Code Hangar has done.";

const srcRoot = new URL("../", import.meta.url);
const read = (relative: string) => readFileSync(new URL(relative, srcRoot), "utf8") as string;

function sourceFiles(dir: URL, prefix = ""): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir) as string[]) {
    if (name === "__tests__" || name === "node_modules") continue;
    const entry = new URL(name, dir);
    if ((statSync(entry) as { isDirectory(): boolean }).isDirectory()) {
      out.push(...sourceFiles(new URL(`${name}/`, dir), `${prefix}${name}/`));
    } else if (/\.(ts|tsx)$/.test(name)) {
      out.push(`${prefix}${name}`);
    }
  }
  return out;
}

// Sentences that claim deleting happens only in Recovery, or that the only way to free
// space is to back up and move. Each was on a screen before decision 13.
const RECOVERY_ONLY_CLAIMS: readonly RegExp[] = [
  /only (?:happens )?(?:in|from) Recovery/i,
  /delet\w*(?: permanently| for good)? isn't here/i,
  /Later, in Recovery, you restore/i,
  /To clean up, back up first, then move/i,
  /separate choice in Recovery/i,
  /separate step,? in Recovery/i,
  /Nothing is deleted here/i,
  /Delete permanently is here too/i
];

// Review & clean keeps its old heading and line only for a build that doesn't offer
// Delete… (onOpenDelete absent). That fallback must stay behind `deleteOffered`.
const REVIEW_FALLBACK = "Free up space in steps you confirm: back up, then move to a recovery folder. Nothing is deleted here; deleting permanently is a separate choice in Recovery.";

describe("copy sweep: deleting is not only in Recovery", () => {
  it("no screen, help, tour or tutorial string says deleting happens only in Recovery", () => {
    const files = sourceFiles(srcRoot);
    expect(files.length).toBeGreaterThan(50);
    expect(files).toContain("BeginnerHelp.tsx");
    expect(files).toContain("views/GuidedTour.tsx");
    for (const file of files) {
      let text = read(file);
      if (file === "views/ReviewImpactView.tsx" && text.includes(REVIEW_FALLBACK)) {
        const at = text.indexOf(REVIEW_FALLBACK);
        expect(text.slice(Math.max(0, at - 400), at), "the old Review & clean line is only a fallback").toContain("deleteOffered");
        text = text.split(REVIEW_FALLBACK).join("");
      }
      for (const claim of RECOVERY_ONLY_CLAIMS) {
        expect(claim.test(text), `${file} matches ${claim}`).toBe(false);
      }
      expect(text.includes(OLD_HELP_LINE), `${file} still has the old help line`).toBe(false);
    }
  });

  it("uses the approved help line and places line in both editions", () => {
    expect(BEGINNER_HELP.safeManage.paragraphs[1]).toBe(HELP_LINE);
    for (const steps of [TOUR_STEP_COPY, connectorGuidedTourStepCopy("first-run", true), connectorGuidedTourStepCopy("replay", true)]) {
      const places = steps.find((step) => step.selector === TOUR_SELECTORS.nav)?.body ?? "";
      const review = steps.find((step) => step.selector === TOUR_SELECTORS.safeManage)?.body ?? "";
      expect(places).toContain(TOUR_PLACES);
      // The AI Connector tour step was shortened in the owner review (24 Nov 2026).
      expect(review).toContain(steps === TOUR_STEP_COPY ? HELP_LINE : "Files are deleted or moved only when you confirm, and moved files can be put back from Recovery.");
      expect(`${places} ${review}`).not.toContain("back it up and move it");
    }
  });

  it("teaches all three ways to delete and where deleted files don't go", () => {
    const words = (id: string) => {
      const tutorial = [...LEARNING_TUTORIALS, ...CONNECTOR_LEARNING_TUTORIALS].find((entry) => entry.id === id);
      expect(tutorial, id).toBeDefined();
      return tutorial!.steps.map((step) => `${step.title} ${step.body} ${step.detail ?? ""}`).join(" ");
    };
    const review = words("review-and-clean");
    for (const label of ["Free up space: delete or move", "Delete…", "Back up, then delete", "Send to the Recycle Bin", "Delete permanently, no backup", "Move to recovery folder…"]) {
      expect(review).toContain(label);
    }
    expect(review).toContain("Files you delete in Review & clean don't come to Recovery");
    expect(review).not.toContain("Free up space: back up, then move");
    expect(words("project-removal")).toContain("copy them back from your backup, or restore them from the Recycle Bin");
    expect(words("ai-cleanup")).toContain("it can never approve or carry out a delete itself");
    expect(BEGINNER_HELP.recover.paragraphs.join(" ")).toContain("Files you delete in Review & clean don't come here.");
    expect(BEGINNER_HELP.protected.paragraphs.join(" ")).toContain("Deleting in Review & clean always leaves them in place.");
  });

  it("gives the glossary the delete words without a second \"Delete permanently\"", () => {
    const settings = read("views/SettingsView.tsx");
    expect(settings).toContain('["Delete from the project", "Review & clean deletes files in one of three ways: back up then delete, send them to the Recycle Bin, or delete them permanently with no copy. Private files stay unless you tick them for that delete; shared files always stay. Deleted files don\'t come to Recovery."]');
    expect(settings).toContain('["Recycle Bin", "Windows\' own bin.');
    expect(settings).toContain("one made before a delete leaves them out, because they stay in the project");
  });
});
