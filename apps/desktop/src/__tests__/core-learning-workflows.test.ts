// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { learningStepText, learningTutorial, visibleLearningTutorials, type LearningTutorialId } from "../views/LearningCenter";

const guide = (id: LearningTutorialId) => learningTutorial(id, false)!;
// Title, body and the "More detail" text: everything the guide shows for a step.
const words = (id: LearningTutorialId) => guide(id).steps.map(learningStepText).join(" ");
// Steps are looked up by their stable id, so a clearer title never breaks a guard.
const stepById = (id: LearningTutorialId, stepId: string) => {
  const found = guide(id).steps.find((entry) => entry.id === stepId);
  if (!found) throw new Error(`Tutorial ${id} has no step ${stepId}`);
  return found;
};
const stepWords = (id: LearningTutorialId, stepId: string) => learningStepText(stepById(id, stepId));
const source = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
const discovery = source("../views/DiscoverView.tsx");
const recovery = source("../views/RecoveryView.tsx");
const finalReview = source("../views/FinalRemoveReviewDialog.tsx");
const project = source("../views/ProjectHomeViews.tsx");
const app = source("../App.tsx");

describe("practical core tutorial contracts (source, not runtime acceptance)", () => {
  it("teaches multiline and exact numeric Values without implying every source expression is editable", () => {
    const tutorial = guide("drafts-and-values");
    const text = words("drafts-and-values");
    const valueEditor = source("../views/project-center/ValueEditor.tsx");
    expect(tutorial.steps).toHaveLength(8);
    expect(tutorial.minutes).toBe(6);
    expect(text).toContain("supported configuration and source files");
    expect(text).toContain("Some complex expressions do not appear in Values");
    const step = stepById("drafts-and-values", "exact-text-and-numbers");
    const stepText = learningStepText(step);
    expect(stepText).toContain("several lines");
    expect(stepText).toContain("CRLF");
    expect(stepText).toContain("hexadecimal");
    expect(stepText).toContain("underscores");
    expect(stepText).toContain("Review checks the new value");
    expect(stepText).toContain("never rounds or converts");
    expect(step.destination ?? tutorial.destination).toEqual({ kind: "project", view: "files" });
    expect(valueEditor).toContain("<textarea ref={bindInput}");
    expect(valueEditor).toContain("Review checks it, and Code Hangar never rounds or converts it");
  });

  it("gives a practical way out when exact mixed-line-break editing is refused", () => {
    const tutorial = guide("drafts-and-values");
    const step = stepById("drafts-and-values", "edit-refused");
    const stepText = learningStepText(step);
    for (const phrase of ["your text stays as it was", "Select the text", "Cut and Paste", "Source", "mixed line breaks"]) {
      expect(stepText).toContain(phrase);
    }
    expect(stepText).toContain("Undo, redo and input methods that compose characters");
    expect(step.destination ?? tutorial.destination).toEqual({ kind: "project", view: "files" });
    expect(source("../views/project-center/valueStringInput.ts")).toContain("so your text stays as it was");
    expect(source("../views/project-center/ValueEditor.tsx")).toContain("Use Cut and Paste instead");
  });

  it("names the real contextual removal entry rather than an imaginary Remove project menu item", () => {
    const text = words("project-removal");
    for (const label of ["Remove…", "Remove from Code Hangar"]) {
      expect(text).toContain(label);
      expect(app).toContain(`label: "${label}"`);
    }
    const removeDialog = source("../views/RemoveProjectDialog.tsx");
    for (const label of ["Remove from AI apps", "Also remove its files", "I've checked the choices above"]) {
      expect(text).toContain(label);
      expect(removeDialog).toContain(label);
    }
    expect(text).not.toContain("choose Remove project");
    // The retired menu names must not come back into the guide.
    expect(text).not.toContain("More removal options");
    expect(text).not.toContain("Unregister from Code Hangar");
  });
  it("keeps the four expanded workflows bounded and available without Connector", () => {
    for (const id of ["find-projects", "discover", "recovery", "project-workspace"] as const) {
      const tutorial = guide(id);
      expect(tutorial.connectorOnly).not.toBe(true);
      expect(tutorial.steps.length).toBeGreaterThanOrEqual(6);
      expect(tutorial.steps.length).toBeLessThanOrEqual(8);
      expect(new Set(tutorial.steps.map((step) => step.title)).size).toBe(tutorial.steps.length);
    }
  });

  it("gives every Local step a stable, unique id", () => {
    for (const tutorial of visibleLearningTutorials(false)) {
      const ids = tutorial.steps.map((step) => step.id);
      for (const id of ids) expect(id, `${tutorial.id} step id`).toMatch(/^[a-z0-9]+(-[a-z0-9]+)*$/);
      expect(new Set(ids).size, `${tutorial.id} step ids`).toBe(ids.length);
    }
  });

  it("teaches the actual Add Projects paths, automatic clear matches and temporary discard", () => {
    const text = words("find-projects");
    const addProjectsSurface = app + source("../views/AddProjectsDialog.tsx") + source("../views/FolderInvestigationBanner.tsx");
    for (const label of ["Search a folder or drive", "Look at a folder without adding it", "Close and forget", "Also include", "AI conversations without a project", "Search it for projects"]) {
      expect(text).toContain(label);
      expect(addProjectsSurface).toContain(label);
    }
    const addProjects = source("../addProjectsDialog.ts");
    expect(text).toContain("Press Start on Find all my projects");
    expect(addProjects).toContain('ADD_PROJECTS_DEEP_SCAN_ACTION = "Start"');
    expect(text).toContain("Add projects › Show progress");
    expect(addProjects).toContain('ADD_PROJECTS_SHOW_PROGRESS_ACTION = "Show progress"');
    for (const phrase of ["Clear matches are added for you", "the rest wait for you to choose", "Projects you already have are left as they are"]) {
      expect(text).toContain(phrase);
      expect(addProjectsSurface).toContain(phrase);
    }
    expect(text).toContain("isn't added to your projects");
    expect(guide("find-projects").summary.toLowerCase()).not.toContain("manual folder");
    expect(text).not.toContain("Manual selection");
    expect(text).not.toContain("Adopt investigation");
    // Find all my projects never refreshes projects you already have.
    expect(text).not.toContain("updates existing");
  });

  it("routes candidate review to Discover and explains excluded roots instead of adding overlaps", () => {
    for (const stepId of ["review-suggestions", "add-what-you-recognise"]) {
      expect(stepById("find-projects", stepId).destination).toEqual({ kind: "discover", view: "projects" });
    }
    for (const label of ["Find projects", "Not seeing a project?", "Include folders with no AI conversation", "Include tool and system folders", "Places checked", "Add to Code Hangar", "Add all", "Already covered"]) {
      expect(words("find-projects")).toContain(label);
      expect(discovery).toContain(label);
    }
    expect(words("find-projects")).toContain("can't be added again");
    expect(words("find-projects")).toContain("Settings › Project folders");
    expect(source("../workspaceRoute.ts")).toContain('return "Project folders"');
  });

  it("keeps every Discover step on its own screen and teaches the document-search prerequisites", () => {
    const tutorial = guide("discover");
    expect(tutorial.steps.map((step) => step.destination ?? tutorial.destination)).toEqual(
      ["projects", "search", "lost", "assets", "duplicates", "organize"].map((view) => ({ kind: "discover", view }))
    );
    const text = stepWords("discover", "search-inside-files");
    for (const label of ["Where to search", "Words to find", "Another project (type its name)…", "Project name or path", "All projects", "Which files", "More filters"]) {
      expect(text).toContain(label);
      expect(discovery).toContain(label);
    }
    expect(text).toContain("at least two characters");
    expect(text).toContain("matches exactly one project");
    expect(text).toContain("private or protected files, and files not scanned yet, aren't searched");
  });

  it("explains running and scoping forgotten/unreferenced searches without calling results safe", () => {
    const lost = stepWords("discover", "forgotten-projects");
    const assets = stepWords("discover", "files-with-no-known-links");
    for (const label of ["Where to search", "Only show if bigger than", "Run search"]) {
      expect(lost).toContain(label);
      expect(assets).toContain(label);
      expect(discovery).toContain(label);
    }
    for (const label of ["Show projects that…", "Word in the name or folder", "Include folders not fully scanned"]) {
      expect(lost).toContain(label);
      expect(discovery).toContain(label);
    }
    for (const label of ["File type", "How sure"]) {
      expect(assets).toContain(label);
      expect(discovery).toContain(label);
    }
    expect(lost).toContain("only at least what's shown");
    expect(lost).toContain("never delete recommendations");
    expect(assets).toContain("How sure describes how certain the link is, not whether the file is safe to remove");
    expect(assets).not.toContain("link clues");
    expect(assets).toContain("runs a cleanup check on that file");
    expect(assets).toContain("a hint, not proof");
  });

  it("teaches candidate sampling before complete duplicate confirmation and its partial/cancel results", () => {
    const text = stepWords("discover", "possible-duplicates");
    for (const label of ["Only files bigger than", "Groups to show", "Find possible duplicates", "Compare every byte", "Compared", "Cancel"]) {
      expect(text).toContain(label);
      expect(discovery).toContain(label);
    }
    expect(text.indexOf("first 64 KB")).toBeGreaterThanOrEqual(0);
    expect(text.indexOf("first 64 KB")).toBeLessThan(text.indexOf("Compare every byte"));
    expect(text).toContain("skipped files");
    expect(text).toContain("Matching bytes still do not prove");
  });

  it("teaches real File links filters, bounded loading and pause/continue separately from rescanning", () => {
    for (const stepId of ["file-links-filters", "load-all-items", "pause-and-continue", "links-to-check"]) {
      expect(stepById("project-workspace", stepId).destination).toEqual({ kind: "project", view: "connections" });
    }
    for (const label of ["All items", "Biggest items", "Caches", "Load all items", "Pause", "Continue", "Try loading again", "Links and files to check", "Shared or protected", "Models with no known links", "Links in the open file"]) {
      expect(words("project-workspace")).toContain(label);
      expect(project).toContain(label);
    }
    expect(words("project-workspace")).toContain("doesn't fix a scan that didn't finish");
    expect(words("project-workspace")).toContain("another project or tool may still use them");
    expect(words("project-workspace")).toContain("No filter here tells you a file is safe to remove");
  });

  it("separates selected-file snapshots, app registrations and non-overwriting held-file restore", () => {
    const text = words("recovery");
    for (const label of ["Previous versions", "AI app project lists you can restore", "Files in the recovery folder", "Restore to another folder…"]) {
      expect(text).toContain(label);
      expect(recovery).toContain(label);
    }
    expect(text).toContain("select the file and open Previous versions");
    expect(text).toContain("today's version is saved first");
    expect(text).toContain("the original place must be free");
    expect(text).toContain("keeps the file's folder structure");
    expect(recovery).toContain("keeps the file's folder structure");
    expect(text).toContain("never overwrites a file that's already there");
  });

  it("covers scoped eligibility, archive proof, capacity and expiry without inventing an archive picker", () => {
    const text = words("recovery");
    for (const label of ["Can be deleted now", "Needs a safety archive first", "Must stay", "See why they must stay…", "Delete permanently…", "Delete permanently from all projects…", "Refresh", "Check again"]) {
      expect(text).toContain(label);
      expect(recovery).toContain(label);
    }
    expect(text).toContain("too many items for one permanent delete");
    expect(text).toContain("the limit still applies");
    expect(text).toContain("more than 5 minutes old");
    expect(text).toContain("Windows may ask for permission; saying no deletes nothing");
    expect(text).toContain("not the safety archives");
    expect(text).not.toContain("Choose an archive folder");
  });

  it("teaches acknowledgement, partial results and exact-batch reconciliation rather than blind retries", () => {
    const text = words("recovery");
    expect(text).toContain("Read the checkbox naming the copies to delete");
    expect(text).toContain("Cancel before it starts changes nothing");
    expect(text).toContain("Stop can't bring back copies already deleted");
    for (const label of ["Result by project", "Items still in the recovery folder or needing a look"]) {
      expect(text).toContain(label);
      expect(finalReview).toContain(label);
    }
    expect(text).toContain("deleted, kept and failed counts");
    expect(text).toContain("Checking how the last permanent delete ended");
    expect(recovery).toContain("Checking how the last permanent delete ended");
    expect(text).toContain("Check and stop this delete appears only when Code Hangar knows which delete is running");
    expect(recovery).toContain("Check and stop this delete");
    expect(text).toContain("an unknown outcome is neither success nor a safe retry");
  });

  it("names only real controls in the review, protection, appearance, system and folder guides", () => {
    const review = source("../views/ReviewImpactView.tsx");
    const settings = source("../views/SettingsView.tsx");
    const cases: readonly [LearningTutorialId, string, readonly string[]][] = [
      ["review-and-clean", review, ["Whole project", "This file", "Run cleanup check", "Things to look at", "Link check", "Files to back up and move", "Free up space: delete or move", "Delete…", "Back up…", "Backup options", "Move to recovery folder…", "Check again"]],
      ["review-and-clean", source("../views/DeleteFilesDialog.tsx"), ["Back up, then delete", "Send to the Recycle Bin", "Delete permanently, no backup", "I understand these files can't be recovered"]],
      ["project-removal", review, ["Delete…", "Back up…", "Move to recovery folder…"]],
      ["protected-locations", settings, ["Built-in rules", "Keep contents hidden", "Let me show individual files", "Show allowed files automatically", "Mark private files in the file list", "Never shown", "Can be shown if you allow it"]],
      ["appearance-and-windows", settings, ["Text size", "Spacing", "High contrast", "Reduce motion", "Open to", "Where I left off", "As I left it", "When you open a document", "Hide it to make room", "Leave it as it is", "Close it"]],
      ["appearance-and-windows", source("../views/SettingsSystemView.tsx"), ["Start quietly with Windows", "Windows and File Explorer", "Offer Code Hangar for Markdown files", "Add to the right-click menu", "Open Windows Default Apps", "Exit Code Hangar", "Support file and word list", "Speed and PC use"]],
      ["scan-maintenance", settings, ["Find folder", "Show all folders", "Refresh projects now", "Pause scanning", "Resume scanning", "Stop scan", "Remove from Code Hangar…", "Start over…", "Shrink Code Hangar's data file", "Add projects…"]],
      ["checks-and-comments", source("../views/project-center/CorrectionChecks.tsx"), ["Check this file", "Quick check (runs nothing)", "Project tests (runs your code)", "Approve…", "Run…", "Command output", "Undo last saved change…"]],
      ["checks-and-comments", source("../views/CommentsPanel.tsx"), ["Add comment"]],
      ["viewer-and-navigation", source("../views/ShellOpenModeDialog.tsx"), ["Read it in Viewer", "Add it as a project", "Pick the project folder myself"]],
      ["viewer-and-navigation", source("../views/StandaloneDocumentView.tsx"), ["Exit Viewer", "Add its folder to my projects", "Edit text"]],
      ["viewer-and-navigation", app, ["Filter projects…"]],
      ["viewer-and-navigation", source("../views/AppSupportCatalog.tsx"), ["Which AI apps Code Hangar understands", "Find an app"]],
      ["discover", source("../views/OrganizeView.tsx"), ["Projects by location", "Model files", "Find model files", "Find possible duplicates", "Compare in Duplicate files", "Review & clean"]]
    ];
    for (const [id, controls, labels] of cases) {
      const text = words(id);
      for (const label of labels) {
        expect(text, `${id} names ${label}`).toContain(label);
        expect(controls, `${label} is a real control`).toContain(label);
      }
    }
    expect(settings).toContain("Save a support file…");
    expect(words("appearance-and-windows")).toContain("Save a support file…");
    // Preview CAN show a private file when the user allows it (SettingsView visibility modes); only search and AI never read it.
    const protection = words("protected-locations");
    expect(protection).not.toContain("preview and AI can't read");
    expect(protection).toContain("Search and AI never read a protected file's contents, whatever you choose");
    expect(protection).toContain("Preview shows one only if you allow it, and never for files in .ssh");
    expect(settings).toContain("You can show one private file at a time, after you confirm.");
    expect(settings).toContain("Files inside a .ssh folder stay hidden.");
    expect(words("scan-maintenance")).toContain("frees unused space inside it");
  });

  it("keeps every safety caveat in the step itself, not behind More detail", () => {
    // More detail is collapsed by default, so a limit that protects files must be in the body.
    const body = (id: LearningTutorialId, stepId: string) => stepById(id, stepId).body;
    const cases: readonly [LearningTutorialId, string, readonly string[]][] = [
      ["review-and-clean", "pick-what-to-check", ["Checking changes nothing"]],
      ["review-and-clean", "read-findings", ["Until Link check says Done, empty lists don't mean none"]],
      ["review-and-clean", "space-estimate", ["an estimate, not a promise", "private and protected files included"]],
      ["review-and-clean", "back-up-first", ["your originals stay where they are"]],
      ["review-and-clean", "move-to-recovery-folder", ["Nothing is deleted", "They still use space in the recovery folder"]],
      ["review-and-clean", "choose-delete-or-move", ["Delete… deletes files from the project"]],
      ["review-and-clean", "pick-how-to-delete", ["The last one keeps no copy", "You confirm the exact count first"]],
      ["review-and-clean", "moved-files-in-recovery", ["can't be undone in Code Hangar", "Safety archives and your backup are kept"]],
      ["review-and-clean", "one-decision-each", ["never start it again blindly"]],
      ["recovery", "restore-moved-file", ["the original place must be free", "Code Hangar never overwrites a file that's already there"]],
      ["recovery", "what-stays", ["not the safety archives", "Windows may ask for permission; saying no deletes nothing"]],
      ["recovery", "confirm-what-you-checked", ["Cancel before it starts changes nothing", "Stop can't bring back copies already deleted"]],
      ["recovery", "read-the-result", ["Partly done isn't done", "press Refresh before you act"]],
      ["recovery", "wait-for-known-result", ["Don't start another delete", "an unknown outcome is neither success nor a safe retry"]],
      ["project-removal", "delete-or-move", ["Moved files still use space in the recovery folder"]],
      ["project-removal", "read-result", ["never repeat either one just because the sidebar didn't update"]]
    ];
    for (const [id, stepId, phrases] of cases) {
      for (const phrase of phrases) expect(body(id, stepId), `${id}/${stepId}`).toContain(phrase);
    }
    // The same caveats are not repeated behind More detail.
    expect(stepById("recovery", "confirm-what-you-checked").detail ?? "").not.toContain("Cancel before it starts");
    expect(stepById("recovery", "restore-moved-file").detail ?? "").not.toContain("Code Hangar never overwrites a file that's already there");
  });

  it("names the Keep them / Delete them notes choice where the removal choices open", () => {
    const step = stepById("project-removal", "open-choices").body;
    const notesChoice = source("../views/RemovedNotesChoice.tsx");
    for (const label of ["Keep them", "Delete them"]) {
      expect(step).toContain(label);
      expect(notesChoice).toContain(`<strong>${label}</strong>`);
    }
    expect(step).toContain("Delete them for good");
    expect(stepById("project-removal", "open-choices").detail).toContain("An example project can't keep them");
  });

  it("keeps the Local guides in the current vocabulary and path style", () => {
    const text = visibleLearningTutorials(false).map((tutorial) => [tutorial.title, tutorial.summary, ...tutorial.steps.map(learningStepText)].join(" ")).join(" ");
    for (const retired of ["Recovery & cleanup", "Scan folders", "Protected locations", "System & diagnostics", "Hangar Map", "Deep Scan", "Discover >", "Settings >", "holding", "inventory", "Unlock", "final removal", "Final removal", "catalog", "evidence"]) {
      expect(text, retired).not.toContain(retired);
    }
    expect(text).toContain("Settings › Project folders");
  });
});
