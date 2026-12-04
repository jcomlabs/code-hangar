import { ArrowRight, BookOpen, CheckCircle2, Clock3, GraduationCap, Minimize2, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode, type Ref } from "react";
import { discoverViewLabel, projectViewLabel, SECTION_LABELS, settingsViewLabel, type SettingsView } from "../workspaceRoute";
import { workspaceSection } from "../workspaceJourney";
import { useDialogFocusTrap } from "../useDialogFocusTrap";
import { canReceiveDialogFocus, restoreDialogFocus } from "../dialogFocus";
import { clearGuideTarget, GUIDE_COACH_MAX_HEIGHT, GUIDE_COACH_MAX_WIDTH, GUIDE_KEEP_CLEAR_ATTRIBUTE, GUIDE_TARGET_ATTRIBUTE, guideAvoidRect, placeGuideCoach, sameGuideCoachPlacement, type GuideCoachPlacement } from "../guideCoachPlacement";
import { AppSupportCatalog } from "./AppSupportCatalog";
import { CORE_WORKFLOW_TUTORIALS } from "./CoreWorkflowTutorials";

// The Local edition has no AI features of its own, so its guides never mention
// sending to AI or AI settings. Each edition-specific sentence below picks its
// words here; Vite drops the unused branch from the Local bundle
// (scripts/check-frontend-edition.mjs checks the built files).
const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";

export type LearningTutorialId =
  | "first-steps"
  | "find-projects"
  | "project-workspace"
  | "what-changed"
  | "files-and-editing"
  | "sessions-and-connections"
  | "discover"
  | "review-and-clean"
  | "recovery"
  | "protected-locations"
  | "appearance-and-windows"
  | "ai-explain"
  | "connected-ai-apps"
  | "learn-code"
  | "ai-cleanup"
  | "manual-ai-tools"
  | "ai-corrections"
  | "shortcuts"
  | "drafts-and-values"
  | "project-removal"
  | "scan-maintenance"
  | "viewer-and-navigation"
  | "checks-and-comments";

export type LearningDestination =
  | { kind: "overview" }
  | { kind: "add-projects" }
  | { kind: "project"; view: "context" | "recap" | "files" | "space" | "connections" | "sessions" }
  | { kind: "discover"; view: "projects" | "search" | "lost" | "assets" | "duplicates" | "organize" }
  | { kind: "review" }
  | { kind: "recovery" }
  | { kind: "settings"; view: SettingsView; section?: "connected-apps" | "manual-tools" | "provider" | "second-opinion" };

export interface LearningStep {
  /** Stable key for tests and the progress bar. Never shown, never renamed with the title. */
  id: string;
  title: string;
  /** One or two short sentences: what to do and what happens. */
  body: string;
  /** Optional finer points, shown behind "More detail". Tutorial search includes it. */
  detail?: string;
  tip?: string;
  destination?: LearningDestination;
}

export interface LearningTutorial {
  id: LearningTutorialId;
  category: "Start here" | "Understand a project" | "Find and clean up" | "Settings" | "AI Connector";
  title: string;
  summary: string;
  minutes: number;
  connectorOnly?: boolean;
  destination: LearningDestination;
  destinationLabel: string;
  steps: readonly LearningStep[];
}

/** Everything a step says, in reading order: title, body, then its "More detail" text. */
/** Skip guide and the close button: any step, and where the guide is found again. */
export const LEARNING_SKIP_HELP = "Close this guide at any step. Open it again any time from Settings › Help & tutorials. Your screen and your files stay as they are.";

/** The one place every tour and guide comes back from, said on that place itself. */
export const LEARNING_REPLAY_NOTE = "Every tour and guide can be skipped at any step and replayed from here: Replay welcome tour for the welcome tour, and the cards below for the guides.";

export function learningStepText(step: LearningStep): string {
  return [step.title, step.body, step.detail ?? ""].join(" ").trim();
}

export const LEARNING_TUTORIALS: readonly LearningTutorial[] = [
  {
    id: "first-steps", category: "Start here", title: "The basic flow", minutes: 4,
    summary: "Add your projects, see what your AI tools changed, then check what you could clean up.",
    destination: { kind: "overview" }, destinationLabel: "Open Projects",
    steps: [
      { id: "start-at-overview", title: "Start at Overview", body: "Projects › Overview lists your projects and shows whether Code Hangar is still scanning them. No projects yet? Press Add projects." },
      { id: "add-projects", title: "Add your projects", body: "In Add projects, choose Find all my projects or Search a folder or drive. Scanning only reads your files; it never runs or changes them.", destination: { kind: "add-projects" } },
      { id: "read-a-project", title: "Read one project", body: "Pick a project in the sidebar, then use its tabs. What changed shows recorded AI work, Project docs the files that explain it, and Files the whole folder.", detail: "AI conversations lists the chats your AI tools saved while working in that folder. Opening any of these only reads it.", destination: { kind: "project", view: "recap" } },
      { id: "check-before-cleaning", title: "Check before you clean up", body: "Review & clean runs a cleanup check: what belongs only to this project, what's shared and what's private. Checking changes nothing.", detail: "Backing up and moving files are separate steps after the check, and each one asks you to confirm.", destination: { kind: "review" } },
      { id: "find-a-guide", title: "Find a guide when you need one", body: "Settings › Help & tutorials lists these guides. In a guide, Show this step opens the matching screen with the guide beside it.", detail: "Which AI apps Code Hangar understands, at the bottom of that page, lists what Code Hangar can read from each app.", destination: { kind: "settings", view: "learning" } }
    ]
  },
  {
    id: "find-projects", category: "Start here", title: "Find and add your projects", minutes: 6,
    summary: "Find all my projects, search a folder or drive, or look at a folder without adding it.",
    destination: { kind: "add-projects" }, destinationLabel: "Open Add projects",
    steps: [
      { id: "choose-what-to-include", title: "Choose what to include", body: "Add projects shows the AI apps with data on this PC. Open Options and, under Also include, tick AI conversations without a project or Agent chats if you want them.", detail: "That list shows app data Code Hangar found, not proof that an app is installed. Turn on the WSL option only if you run AI tools in WSL, and wait until Code Hangar has saved that choice." },
      { id: "find-all-my-projects", title: "Find all my projects", body: "Press Start on Find all my projects. Clear matches are added for you; the rest wait for you to choose.", detail: "It reads the project lists and conversations your AI apps keep on this PC. Projects you already have are left as they are. Nothing is sent anywhere, and no project file changes." },
      { id: "search-one-folder", title: "Search a folder or drive", body: "Choose Search a folder or drive and pick a place, even C:. Only projects inside it are listed.", detail: "Clear matches are added for you and the rest wait for you. Conversations saved elsewhere are still read to find links, using your Also include choices. Cancelling the folder picker starts nothing." },
      { id: "follow-progress", title: "Follow the progress", body: "A panel shows each step while Code Hangar finds and scans your projects. Hide it any time; Add projects › Show progress brings it back.", detail: "Finding a project and finishing its scan are separate steps. Until a scan finishes, its sizes are only \"at least\" and aren't ready for cleanup decisions." },
      { id: "review-suggestions", title: "Review the suggestions", body: "Open Projects › Find projects and press Find projects. Read each suggestion's folder and reasons before you add it.", detail: "Missing a project? Open “Not seeing a project?” and try Include folders with no AI conversation or Include tool and system folders. Places checked shows where Code Hangar looked.", destination: { kind: "discover", view: "projects" } },
      { id: "add-what-you-recognise", title: "Add only what you recognise", body: "Press Add to Code Hangar on each project you want, or Add all after checking the whole list.", detail: "Already covered means the folder is inside, or contains, a project folder you added, so it can't be added again. To see the folders you have, open Settings › Project folders.", destination: { kind: "discover", view: "projects" } },
      { id: "open-the-new-project", title: "Open the new project", body: "Pick it in the sidebar and start with Project docs. Wait for its scan to finish before you trust its sizes.", detail: "If it shows Not scanned yet or Changed since last scan, press Re-scan project or use Settings › Project folders. Adding, scanning and understanding a project are three separate steps.", destination: { kind: "project", view: "context" } },
      { id: "look-without-adding", title: "Look at a folder without adding it", body: "In Add projects, choose Look at a folder without adding it. Code Hangar shows what the folder is and how big it is, but it isn't added to your projects.", detail: "Press Close and forget when you're done; the folder and its files stay where they are. To add projects from that folder, press Search it for projects." }
    ]
  },
  {
    id: "project-workspace", category: "Understand a project", title: "Find your way around a project", minutes: 7,
    summary: "Read Project docs and Files, understand Disk space, then explore File links.",
    destination: { kind: "project", view: "context" }, destinationLabel: "Open the current project",
    steps: [
      { id: "project-docs", title: "Start with Project docs", body: "Project docs lists the files that explain the project: README, AGENTS.md, CLAUDE.md, docs, prompts and rules. Opening one only reads it.", detail: "Start with these docs shows the most useful ones first, and Show all lists the rest. Code Hangar never runs the instructions inside them." },
      { id: "files-tree", title: "Files shows every file", body: "Files shows the whole folder tree. Open a folder, then select a file to read it.", detail: "The Details panel explains the selected item: its size, whether it's protected and what links to it. A hidden or unavailable preview doesn't mean the file is empty.", destination: { kind: "project", view: "files" } },
      { id: "disk-space", title: "Read Disk space", body: "Disk space shows Space on disk and Total file size. They can differ, and neither one says what's safe to delete.", detail: "If the scan didn't finish, sizes are at least what's shown; press Re-scan project to update them. See biggest items shows what takes the most space.", destination: { kind: "project", view: "space" } },
      { id: "file-links-filters", title: "Explore File links", body: "File links shows which files link to each other. Start with All items, then choose Workflows, Models, Caches or Biggest items.", detail: "Open an item to see what links to it and what it links to. No filter here tells you a file is safe to remove.", destination: { kind: "project", view: "connections" } },
      { id: "load-all-items", title: "Load everything when you need it", body: "The first load has a size limit. Press Load all items to load the rest in batches; Code Hangar asks you first.", detail: "A separate warning that the project wasn't fully scanned is about the scan itself. Loading all items doesn't fix a scan that didn't finish: re-scan the project for that.", destination: { kind: "project", view: "connections" } },
      { id: "pause-and-continue", title: "Pause and continue loading", body: "Pause stops after the current batch and keeps what's loaded. Continue picks up where it paused; it doesn't start over.", detail: "If loading fails, press Try loading again. A paused list isn't a complete one.", destination: { kind: "project", view: "connections" } },
      { id: "links-to-check", title: "Look at links that need a check", body: "Choose Links and files to check, or Shared or protected, and read each item before you act.", detail: "Broken, unclear and unreadable links each need a different look. Models with no known links only means no workflow here links to them; another project or tool may still use them. Links in the open file shows the links of the file you have open.", destination: { kind: "project", view: "connections" } },
      { id: "panels", title: "Make room to read", body: "Collapse the project list or the Details panel when you need more room. Drag a panel's edge to resize it.", detail: "Settings › Appearance & startup has Reset panel sizes, and chooses which panels are open when Code Hangar starts.", destination: { kind: "settings", view: "appearance" } }
    ]
  },
  {
    id: "what-changed", category: "Understand a project", title: "Understand What changed", minutes: 5,
    summary: "See new AI work, check where each change came from, mark it reviewed and look back at older work.",
    destination: { kind: "project", view: "recap" }, destinationLabel: "Open What changed",
    steps: [
      { id: "new-ai-work", title: "Start from New AI work to review", body: "On Projects › Overview, the New AI work to review card lists projects with newer AI conversations. Open one to see what changed.", detail: "A conversation without a date isn't proof that nothing changed. If some conversations couldn't be read, this list may be missing some.", destination: { kind: "overview" } },
      { id: "time-range", title: "Choose what to show", body: "What changed opens on New since you last reviewed. Choose Everything found to see older work too.", detail: "Before your first review, both show everything. Marking a review never deletes what Code Hangar found." },
      { id: "follow-a-source", title: "Follow one source", body: "Start with All new changes together, then pick Changes Git can see or a single AI conversation.", detail: "Open the file or conversation behind any change that matters to you. Git shows what's different now, not which AI made the change." },
      { id: "notice-gaps", title: "Notice what's missing", body: "Sources that couldn't be read, scans that didn't finish and unsure links are marked. Check them before you decide something is unused." },
      { id: "mark-reviewed", title: "Mark as reviewed", body: "Press Mark as reviewed after reading. Next time, New since you last reviewed starts from there.", detail: "Marking doesn't approve code, clean anything up or make Git changes. Saved from earlier reviews keeps the changes you marked, even after a conversation is gone." },
      { id: "save-summary", title: "Save a summary to share", body: "Save a summary to share saves an HTML file with counts only. It leaves out the project name, paths, file names, prompts, conversations and code.", detail: "It's a summary, not a backup of your code." },
      { id: "then-review-clean", title: "Then go to Review & clean", body: connectorFrontendBuild
        ? "Once you understand the work, run a cleanup check in Review & clean. An AI summary doesn't replace that check."
        : "Once you understand the work, run a cleanup check in Review & clean.", destination: { kind: "review" } }
    ]
  },
  {
    id: "files-and-editing", category: "Understand a project", title: "Read and edit files", minutes: 6,
    summary: "Read, search, edit safely, change single values and go back to a previous version.",
    destination: { kind: "project", view: "files" }, destinationLabel: "Open Files",
    steps: [
      { id: "read-or-source", title: "Read a file or its source", body: "Markdown opens formatted; Source shows its plain text. On this page jumps between headings.", detail: "Find (Ctrl+F) searches the file you have open, and Enter moves to the next match. Private and protected contents stay hidden." },
      { id: "tabs-and-place", title: "Use tabs and keep your place", body: "Tabs switch between open files. Rendered and Source keep separate scroll positions for each file, but not after restart.", detail: "Back and Forward move between screens first, then between files you opened. Unsaved changes stay when you switch files; the unsaved button at the top of the window brings you back to them." },
      { id: "read-comfortably", title: "Read comfortably", body: "Source line numbers help you point to a line; they're not part of copied text. Click the document, then use Page Up and Page Down.", detail: "Long Source lines scroll sideways. Settings › Appearance & startup changes text size, spacing and contrast.", destination: { kind: "settings", view: "appearance" } },
      { id: "turn-on-editing", title: "Turn on editing for one project", body: "Editing is off at first. Press Edit text or Values, then tick the box to turn on editing.", detail: "Turning editing on writes nothing by itself. Windows asks once; your saves in that project then don't ask again until editing is off. It turns off again when you change project or close Code Hangar." },
      { id: "review-then-save", title: "Review, then save one file", body: "In Edit text, make your change and press Review change. Check the removed and added lines, tick the box, then press Save this change.", detail: "A previous version is saved first, so you can go back." },
      { id: "file-changed-elsewhere", title: "If another app changed the file", body: "If Review change says the file changed on disk, nothing is saved. Press the unsaved button at the top, choose Copy text and keep your text somewhere safe.", detail: "Open the file again and choose Source to read what it says now. Reloading keeps your unsaved text, but it doesn't merge the two versions. Then go back to Edit text, press Discard changes, make the changes you still want and review again." },
      { id: "values", title: "Change single values", body: "Values lists single settings in supported files. Change one, press Review, then save it.", detail: "If another app changed the file, press Reload values. Your earlier text is kept under Changes to check, so you can compare it with the current value before you choose." },
      { id: "restore-version", title: "Go back to a previous version", body: "Select the file and open Previous versions, or find it in Recovery. Compare shows the difference and changes nothing.", detail: "To restore, turn on editing, open the version in Edit text and press Restore this version. Code Hangar saves the current version first.", destination: { kind: "recovery" } }
    ]
  },
  {
    id: "sessions-and-connections", category: "Understand a project", title: "AI conversations and File links", minutes: 4,
    summary: "Read the chats your AI tools saved, and see how your project's files link together.",
    destination: { kind: "project", view: "sessions" }, destinationLabel: "Open AI conversations",
    steps: [
      { id: "conversations-on-this-pc", title: "AI conversations are saved on this PC", body: "Code Hangar reads the chats your AI tools saved on this PC. Some aren't linked to a project, and some details may be missing." },
      { id: "filter-first", title: "Filter before you scroll", body: "Type in Filter conversations, or show one app at a time. Big groups stay short until you ask for more." },
      { id: "open-conversation", title: "Open a conversation", body: "Opening a conversation only reads it, and secrets are hidden. Tool activity is shortened for reading but kept apart from the AI's replies.", detail: "Big conversations open on their newest part; press Load everything to read the rest. See what this conversation changed opens What changed for it." },
      { id: "file-links-how-sure", title: "File links say how sure they are", body: "Open File links to see how files, models and workflows link. Read How sure before you treat a link as fact.", destination: { kind: "project", view: "connections" } }
    ]
  },
  {
    id: "discover", category: "Find and clean up", title: "Search and tidy-up tools", minutes: 7,
    summary: "Find projects, search inside files, spot forgotten projects, files with no known links, duplicates and what takes space.",
    destination: { kind: "discover", view: "projects" }, destinationLabel: "Open Find projects",
    steps: [
      { id: "find-projects-and-conversations", title: "Find projects and AI conversations", body: "In Projects › Find projects, press Find projects or Find AI conversations. Add a suggestion with Add to Code Hangar.", detail: "Folders already in Code Hangar are never added twice. If one is missing, look under “Not seeing a project?” below the list. Conversations are grouped by app; open one to read it." },
      { id: "search-inside-files", title: "Search inside files", body: "Choose Where to search, type at least two characters in Words to find, then press Search.", detail: "Another project (type its name)… needs a Project name or path that matches exactly one project, or choose All projects. Which files and More filters narrow the search. No results? Widen one filter: private or protected files, and files not scanned yet, aren't searched.", destination: { kind: "discover", view: "search" } },
      { id: "forgotten-projects", title: "Treat forgotten projects as a lead", body: "Set Where to search and Only show if bigger than, choose Show projects that…, then press Run search.", detail: "Add a Word in the name or folder if you like. Include folders not fully scanned adds folders whose sizes are only at least what's shown. Each result lists its reasons, and its Review & clean button runs a cleanup check on it. Results are leads, never delete recommendations.", destination: { kind: "discover", view: "lost" } },
      { id: "files-with-no-known-links", title: "Check files with no known links", body: "Set Where to search, Only show if bigger than, File type and How sure, then press Run search.", detail: "How sure describes how certain the link is, not whether the file is safe to remove. Open a result to read the file; its Review & clean button runs a cleanup check on that file. No known link is a hint, not proof: another program may still need it.", destination: { kind: "discover", view: "assets" } },
      { id: "possible-duplicates", title: "Compare possible duplicates", body: "Set Where to search, Only files bigger than, File type and Groups to show, then press Find possible duplicates. Results only match size and the first 64 KB.", detail: "Current file is fastest when a file is open. Press Compare every byte on a group before you call its files identical; Cancel stops after the current file. Compared shows the result, including any skipped files. Matching bytes still do not prove that every copy is extra.", destination: { kind: "discover", view: "duplicates" } },
      { id: "storage-overview", title: "See what takes space", body: "In Review & clean › Storage overview, Projects by location groups your projects by folder. Model files lists model files nothing links to, after you press Find model files.", detail: "Open reads a model file. Find possible duplicates compares only size and the first part; Compare in Duplicate files compares every byte. A model file's Review & clean button runs a cleanup check on that file. Nothing on this page deletes anything.", destination: { kind: "discover", view: "organize" } }
    ]
  },
  {
    id: "review-and-clean", category: "Find and clean up", title: "Review & clean safely", minutes: 7,
    summary: "Run a cleanup check, then delete files from the project or move them to a recovery folder, and know what each way keeps.",
    destination: { kind: "review" }, destinationLabel: "Open Review & clean",
    steps: [
      { id: "pick-what-to-check", title: "Pick what to check", body: "Review & clean works on the project selected in the sidebar. Choose Whole project or This file, then press Run cleanup check. Checking changes nothing.", detail: "With a folder open in Files, This folder checks just that folder and everything in it. A check of one file or folder is never a whole-project removal." },
      { id: "read-findings", title: "Read what the check found", body: "Summary shows what belongs only to this project, what's shared and what's private. Things to look at lists what to check. Until Link check says Done, empty lists don't mean none.", detail: "Until Link check says Done, the space estimate isn't known yet, and delete, backup and move wait." },
      { id: "space-estimate", title: "Read the space estimate", body: "Space you could free is an estimate, not a promise. Files to back up and move lists what a backup and move would handle, private and protected files included.", detail: "The estimate leaves out anything shared, private or protected. Before a backup or move includes private and protected files, Code Hangar warns you." },
      { id: "choose-delete-or-move", title: "Choose delete or move", body: "Under Free up space: delete or move, Delete… deletes files from the project. Back up… and Move to recovery folder… take them to a folder you can restore from.", detail: "Deleting always leaves private files, protected files and shared files where they are. A move can include private and protected files, after a warning." },
      { id: "pick-how-to-delete", title: "Pick how to delete", body: "Delete… offers Back up, then delete (recommended), Send to the Recycle Bin, or Delete permanently, no backup. The last one keeps no copy. You confirm the exact count first.", detail: "Back up, then delete checks every copy before it deletes anything, and the backup stays. Send to the Recycle Bin appears only when the Recycle Bin can take the files; the space is freed when it's emptied. Delete permanently, no backup needs I understand these files can't be recovered. Stop keeps the rest in the project." },
      { id: "back-up-first", title: "Or back up, then move", body: "To keep the files in a recovery folder instead, press Back up… and pick an empty folder. Code Hangar checks every copy, and your originals stay where they are.", detail: "Backup options sets a name tag, or allows a folder on the same drive. You can stop after this step. A backup you stop isn't a backup: it leaves partial copies behind, so use an empty folder next time." },
      { id: "move-to-recovery-folder", title: "Move to a recovery folder", body: "Then press Move to recovery folder…, pick a folder and confirm. Nothing is deleted, and you can restore the files from Recovery. They still use space in the recovery folder.", detail: "Pick a recovery folder on the same drive as the project. Back up… and Move to recovery folder… each ask you to confirm. Moved files keep using that space until you delete them permanently. When you remove a whole project, it leaves your lists only after all its files are gone and its folder is empty." },
      { id: "moved-files-in-recovery", title: "Moved files wait in Recovery", body: "In Recovery, you restore moved files or delete them permanently. A permanent delete can't be undone in Code Hangar. Safety archives and your backup are kept.", detail: "There is no automatic timer. Delete permanently needs a safety archive and its own confirmation. Files you delete in Review & clean don't come to Recovery.", destination: { kind: "recovery" } },
      { id: "one-decision-each", title: "Each action needs its own decision", body: "A check of one file approves nothing for another. If an action fails or its result is unclear, read the message first, and never start it again blindly.", detail: "If files changed since the check, press Check again before you delete, back up or move. Delete, backup and move refuse to run on an out-of-date check." }
    ]
  },
  {
    id: "recovery", category: "Find and clean up", title: "Restore files and delete permanently", minutes: 7,
    summary: "Restore files you moved, go back to a previous version, and delete copies permanently when you're sure.",
    destination: { kind: "recovery" }, destinationLabel: "Open Recovery",
    steps: [
      { id: "which-kind-of-restore", title: "Choose what you need back", body: "For an earlier edit, select the file and open Previous versions. Compare first; when you restore, today's version is saved first.", detail: "AI app project lists you can restore is different: Restore puts a project back on that app's list, not its files. Reopen the app afterwards." },
      { id: "restore-moved-file", title: "Restore a moved file", body: "Files in the recovery folder lists what you moved. Restore puts a file back where it was; the original place must be free. Code Hangar never overwrites a file that's already there.", detail: "Files are grouped by project. Restore to another folder… keeps the file's folder structure in the folder you pick, and never overwrites either. Restore all [count] files restores every file of that project the same way, one at a time. Restoring a project's files to their original folder adds the project back to your list; restoring them to another folder doesn't, so add it again with Add projects if you need it. Restoring an AI app's project list is separate. Newer files and Older files page through up to 80 files at a time." },
      { id: "what-can-be-deleted", title: "See what can be deleted", body: "Delete permanently from the recovery folder sorts files into Can be deleted now, Needs a safety archive first and Must stay.", detail: "Needs a safety archive first means Code Hangar must make and check an extra copy before deleting. Files that must stay remain in the recovery folder; See why they must stay… explains why. Not every file in a project can be deleted." },
      { id: "one-project-or-all", title: "Check one project or all of them", body: "Press Delete permanently… beside one project, or Delete permanently from all projects… for every project. Read the names, paths, counts and the files that must stay.", detail: "A check is valid for 5 minutes. When it's more than 5 minutes old, the Refresh button becomes Check again. If there are too many items for one permanent delete, try one project at a time; the limit still applies." },
      { id: "what-stays", title: "Know what stays", body: "A permanent delete removes the copies in the recovery folder, not the safety archives. Windows may ask for permission; saying no deletes nothing.", detail: "Code Hangar may first make and check safety archives. Those archives still use space, so you may free less than the files' total size." },
      { id: "confirm-what-you-checked", title: "Confirm only what you checked", body: "Read the checkbox naming the copies to delete, then press Delete [count] items permanently. Cancel before it starts changes nothing. Stop can't bring back copies already deleted.", detail: "The checkbox also names the drive, the files that stay and the archives kept. Stop finishes only the current group of files, which must go together; everything not yet deleted stays in the recovery folder." },
      { id: "read-the-result", title: "Read the result, not just the progress", body: "Read the deleted, kept and failed counts, Result by project and Items still in the recovery folder or needing a look. Partly done isn't done: press Refresh before you act.", detail: "Safety archives are kept. A screen that didn't refresh is no reason to repeat a delete." },
      { id: "wait-for-known-result", title: "Wait for a known result", body: "Checking how the last permanent delete ended means the result isn't known yet. Don't start another delete: an unknown outcome is neither success nor a safe retry.", detail: "Press Refresh to look again. Check and stop this delete appears only when Code Hangar knows which delete is running." }
    ]
  },
  {
    id: "protected-locations", category: "Settings", title: "Protected files", minutes: 4,
    summary: "What stays hidden, how to show a private file until you close Code Hangar, and what protection doesn't do.",
    destination: { kind: "settings", view: "protection" }, destinationLabel: "Open Protected files",
    steps: [
      { id: "two-levels", title: "Two kinds of protection", body: `Protected files keep their contents hidden: no preview, no search${connectorFrontendBuild ? ", never sent to AI" : ""}. Files in .ssh are Never shown; others Can be shown if you allow it.`, detail: "Built-in rules decide which files are private or protected, and you can't change them here. Names, folders and sizes still show." },
      { id: "show-until-close", title: "Showing lasts until you close Code Hangar", body: "Under Showing what's inside private files, choose Keep contents hidden, Let me show individual files or Show allowed files automatically.", detail: connectorFrontendBuild
        ? "Your choice resets when you close Code Hangar. Showing a file never saves its text, makes it searchable or lets AI read it."
        : "Your choice resets when you close Code Hangar. Showing a file never saves its text or makes it searchable." },
      { id: "mark-in-file-list", title: "Marking is only visual", body: "Mark private files in the file list only changes how those files look. It never shows what's inside." },
      { id: "protection-everywhere", title: "Protection applies everywhere", body: connectorFrontendBuild
        ? "Search and AI never read a protected file's contents, whatever you choose. Preview shows one only if you allow it, and never for files in .ssh."
        : "Search never reads a protected file's contents, whatever you choose. Preview shows one only if you allow it, and never for files in .ssh.", detail: "A hidden preview doesn't mean the file is empty. Protected doesn't mean untouched: if you back up and move a project, private and protected files are included, and Code Hangar warns you first." }
    ]
  },
  {
    id: "appearance-and-windows", category: "Settings", title: "Appearance, startup and Windows", minutes: 5,
    summary: "Make text easier to read, choose your first screen, and see how closing differs from exiting.",
    destination: { kind: "settings", view: "appearance" }, destinationLabel: "Open Appearance & startup",
    steps: [
      { id: "readable", title: "Make Code Hangar easier to read", body: "In Appearance & startup, set Text size and Spacing. High contrast sharpens grey text and borders; Reduce motion calms animations.", detail: "None of these change your files. Light or dark is the Light/Dark switch in the top bar." },
      { id: "first-screen", title: "Choose your first screen", body: "Open to picks Overview or Where I left off. The project sidebar and Details panel can open, stay collapsed or open As I left it." },
      { id: "document-open", title: "Choose what happens when a document opens", body: "Under When you open a document, Project sidebar can Hide it to make room or Leave it as it is. Details panel can Leave it as it is or Close it.", detail: "Hide it to make room and Leave it as it is are the starting choices. None of these change your files." },
      { id: "close-or-exit", title: "Closing versus exiting", body: "Closing the window keeps Code Hangar running in the tray, near the clock. To quit, choose Exit Code Hangar in the tray menu.", detail: "Settings › System › Start quietly with Windows starts it hidden when you sign in. If you have unsaved changes, Code Hangar asks before it closes.", destination: { kind: "settings", view: "advanced" } },
      { id: "open-from-explorer", title: "Open files from File Explorer", body: "Settings › System › Windows and File Explorer has two switches: Offer Code Hangar for Markdown files and Add to the right-click menu.", detail: "You can turn both off any time. Windows still decides your default apps; Open Windows Default Apps takes you there, and Code Hangar never forces it.", destination: { kind: "settings", view: "advanced" } },
      { id: "troubleshooting", title: "Get help with a problem", body: "Settings › System shows what this version of Code Hangar can do. Under Support file and word list, Save a support file… makes a small file for troubleshooting.", detail: "The support file leaves out project names, file names, paths, conversations and code. Speed and PC use sets how hard big scans work your PC.", destination: { kind: "settings", view: "advanced" } }
    ]
  },
  {
    id: "shortcuts", category: "Start here", title: "Hover help and shortcuts", minutes: 2,
    summary: "Get a quick explanation of any button, and jump anywhere with the keyboard.",
    destination: { kind: "overview" }, destinationLabel: "Open Projects",
    steps: [
      { id: "hover", title: "Hover before you click", body: "Point at any button: the status bar at the bottom says what it does and whether it changes files." },
      { id: "quick-open", title: "Quick open is Ctrl+P", body: "Jump to a project or file by typing part of its name or folder, without opening the sidebar." },
      { id: "commands", title: "Commands is Ctrl+K", body: "Find any action by name. An action you can't use yet says what's missing, such as Pick a project." },
      { id: "back-forward", title: "Back and Forward remember where you were", body: "Back and Forward (Alt+Left and Alt+Right) move between screens and opened files. Viewer stays separate from your projects." },
      { id: "running-tasks", title: "See what's running", body: "While Code Hangar is busy, a button at the top of the window says how many tasks are running. Open it to see each one and stop it where that's safe.", detail: "A file being saved can't be stopped halfway, so it says why instead. Nothing is stopped until you press Stop." }
    ]
  },
  ...CORE_WORKFLOW_TUTORIALS
] as const;

export function visibleLearningTutorials(connectorBuild: boolean, extraTutorials: readonly LearningTutorial[] = []) {
  return [...LEARNING_TUTORIALS, ...(connectorBuild ? extraTutorials : [])]
    .filter((tutorial) => connectorBuild || !tutorial.connectorOnly);
}

export function learningTutorial(id: LearningTutorialId, connectorBuild: boolean, extraTutorials: readonly LearningTutorial[] = []) {
  return visibleLearningTutorials(connectorBuild, extraTutorials).find((tutorial) => tutorial.id === id) ?? null;
}

export function filterLearningTutorials(tutorials: readonly LearningTutorial[], query: string) {
  const words = query.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
  return tutorials.filter((tutorial) => {
    const text = [tutorial.title, tutorial.summary, tutorial.category, ...tutorial.steps.map(learningStepText)].join(" ").toLocaleLowerCase();
    return words.every((word) => text.includes(word));
  });
}

/** The name of the screen Show this step opens, in the words the navigation uses. */
export function learningDestinationName(destination: LearningDestination): string {
  switch (destination.kind) {
    case "overview": return `${SECTION_LABELS.projects} › Overview`;
    case "add-projects": return "Add projects";
    case "review": return SECTION_LABELS.review;
    case "recovery": return SECTION_LABELS.recovery;
    case "project": return `Project › ${projectViewLabel(destination.view)}`;
    case "discover": return `${SECTION_LABELS[workspaceSection("discover", destination.view) === "review" ? "review" : "projects"]} › ${discoverViewLabel(destination.view)}`;
    case "settings": {
      // Only the AI Connector's guides point at a settings section, so the Local
      // bundle carries none of these AI names.
      const section = connectorFrontendBuild && destination.section
        ? { "connected-apps": "Connected AI apps", "manual-tools": "Set up another AI tool manually", provider: "Set up Explain with AI", "second-opinion": "Second opinion" }[destination.section]
        : null;
      return `${SECTION_LABELS.settings} › ${settingsViewLabel(destination.view)}${section ? ` › ${section}` : ""}`;
    }
  }
}

/** The guide may outlive its launch screen. Only retain actual focused controls
 * or the application's own header trigger; never discover a target in documents. */
export function restoreLearningGuideFocus(surface: HTMLElement, candidates: readonly (HTMLElement | null)[]) {
  restoreDialogFocus(surface, () => candidates.find((candidate): candidate is HTMLElement => Boolean(candidate && canReceiveDialogFocus(candidate))) ?? null, []);
}

function LearningModal({ children, onClose, onArrow, surfaceRef }: {
  children: ReactNode; onClose: () => void; onArrow: (event: KeyboardEvent<HTMLElement>) => void;
  surfaceRef: (element: HTMLElement | null) => void;
}) {
  const { dialogRef, onDialogKeyDown } = useDialogFocusTrap<HTMLElement>(onClose);
  return <div ref={surfaceRef} className="learning-dialog-backdrop" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
    <section ref={dialogRef} className="learning-dialog" role="dialog" aria-modal="true" aria-labelledby="learning-dialog-title" aria-describedby="learning-step-content"
      onKeyDown={(event) => { onDialogKeyDown(event); if (!event.defaultPrevented) onArrow(event); }}>
      {children}
    </section>
  </div>;
}

export function LearningWizardDialog({
  tutorialId, connectorBuild, extraTutorials = [], onClose, onComplete, onOpenDestination
}: {
  tutorialId: LearningTutorialId;
  connectorBuild: boolean;
  extraTutorials?: readonly LearningTutorial[];
  onClose: () => void;
  /** Called on Finish with how many guides this edition has (for the "x of N guides read" moment). */
  onComplete: (totalGuides: number) => void;
  onOpenDestination: (destination: LearningDestination) => void;
}) {
  const tutorial = learningTutorial(tutorialId, connectorBuild, extraTutorials);
  const [index, setIndex] = useState(0);
  const [practicing, setPracticing] = useState(false);
  const [minimized, setMinimized] = useState(false);
  const resumeRef = useRef<HTMLButtonElement | null>(null);
  const nextRef = useRef<HTMLButtonElement>(null);
  const [originalFocus] = useState(() => typeof document !== "undefined" && document.activeElement instanceof HTMLElement ? document.activeElement : null);
  const lastExternalFocusRef = useRef<HTMLElement | null>(originalFocus);
  const guideSurfaceRef = useRef<HTMLElement | null>(null);
  const headerTriggerRef = useRef<HTMLElement | null>(null);
  const focusLifecycleMountedRef = useRef(false);
  const setGuideSurface = useCallback((surface: HTMLElement | null) => {
    if (!surface) return; // Keep the departing surface for the post-commit check.
    guideSurfaceRef.current = surface;
    headerTriggerRef.current = surface.closest(".app-shell")?.querySelector<HTMLElement>(':scope > header.topbar button[aria-label="Guide this area"]') ?? null;
  }, []);
  const step = tutorial?.steps[index];
  const isLast = Boolean(tutorial && index === tutorial.steps.length - 1);

  useEffect(() => {
    focusLifecycleMountedRef.current = true;
    const document = guideSurfaceRef.current?.ownerDocument;
    const rememberExternalFocus = (event: FocusEvent) => {
      const target = event.target;
      if (target instanceof HTMLElement && !guideSurfaceRef.current?.contains(target) && canReceiveDialogFocus(target)) lastExternalFocusRef.current = target;
    };
    document?.addEventListener("focusin", rememberExternalFocus);
    return () => {
      focusLifecycleMountedRef.current = false;
      document?.removeEventListener("focusin", rememberExternalFocus);
      const surface = guideSurfaceRef.current;
      queueMicrotask(() => {
        // Ignore StrictMode's cleanup/re-setup and preserve deliberate focus
        // already moved outside the guide by navigation or another modal.
        if (!focusLifecycleMountedRef.current && surface) restoreLearningGuideFocus(surface, [lastExternalFocusRef.current, originalFocus, headerTriggerRef.current]);
      });
    };
  }, [originalFocus]);

  useEffect(() => { setIndex(0); setPracticing(false); setMinimized(false); }, [tutorialId]);
  useEffect(() => { if (!practicing) nextRef.current?.focus(); }, [index, practicing]);
  useEffect(() => { if (minimized) resumeRef.current?.focus(); }, [minimized]);

  // While you try a step, the card keeps clear of the section that step showed
  // (and its "?"): it moves below, beside or above it, back home when it can.
  const [coachPlacement, setCoachPlacement] = useState<GuideCoachPlacement | null>(null);
  useLayoutEffect(() => {
    if (!practicing || minimized) {
      setCoachPlacement(null);
      return;
    }
    const surface = guideSurfaceRef.current;
    const view = surface?.ownerDocument.defaultView;
    if (!surface || !view) return;
    const update = () => {
      if (!surface.isConnected) return;
      const width = Math.min(GUIDE_COACH_MAX_WIDTH, view.innerWidth - 32);
      const height = Math.min(surface.scrollHeight, view.innerHeight * 0.65, GUIDE_COACH_MAX_HEIGHT);
      const next = placeGuideCoach({ width, height }, guideAvoidRect(surface.ownerDocument), { width: view.innerWidth, height: view.innerHeight });
      setCoachPlacement((current) => sameGuideCoachPlacement(current, next) ? current : next);
    };
    update();
    // The section is marked a frame after its screen opens, and a lazy screen's
    // keep-clear controls appear after it loads, so watch for both. One measure per frame.
    let frame: number | null = null;
    const scheduleUpdate = () => {
      if (frame !== null) return;
      frame = view.requestAnimationFrame(() => {
        frame = null;
        update();
      });
    };
    const observer = new MutationObserver(scheduleUpdate);
    observer.observe(surface.ownerDocument.body, { attributes: true, attributeFilter: [GUIDE_TARGET_ATTRIBUTE, GUIDE_KEEP_CLEAR_ATTRIBUTE], childList: true, subtree: true });
    view.addEventListener("resize", update);
    view.addEventListener("scroll", update, true);
    return () => {
      if (frame !== null) view.cancelAnimationFrame(frame);
      observer.disconnect();
      view.removeEventListener("resize", update);
      view.removeEventListener("scroll", update, true);
    };
  }, [practicing, minimized, index]);
  // A closed guide leaves no section marked.
  useEffect(() => () => {
    if (typeof document !== "undefined") clearGuideTarget(document);
  }, []);

  if (!tutorial || !step) return null;
  const destinationName = learningDestinationName(step.destination ?? tutorial.destination);
  const onArrow = (event: KeyboardEvent<HTMLElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      event.preventDefault();
      event.stopPropagation();
      setIndex((value) => Math.max(0, Math.min(tutorial.steps.length - 1, value + (event.key === "ArrowLeft" ? -1 : 1))));
    }
  };
  const showStep = () => {
    // A section an earlier step showed is no longer the one to keep clear of.
    const doc = guideSurfaceRef.current?.ownerDocument;
    if (doc) clearGuideTarget(doc);
    setMinimized(false);
    setPracticing(true);
    onOpenDestination(step.destination ?? tutorial.destination);
  };
  const contents = <>
    <header>
      <div><span className="learning-eyebrow">{tutorial.category} · {tutorial.minutes} min</span>
        <h2 id="learning-dialog-title">{tutorial.title}</h2></div>
      {practicing ? <button className="icon-button" type="button" aria-label="Minimize guide" data-help="Shrink this guide to a small button while you try the step on screen. Press it to carry on reading." onClick={() => setMinimized(true)}><Minimize2 size={17} /></button> : null}
      <button className="icon-button" type="button" aria-label="Close tutorial" data-help={LEARNING_SKIP_HELP} onClick={onClose}><X size={18} /></button>
    </header>
    <div className="learning-progress" role="progressbar" aria-label="Tutorial reading progress" aria-valuemin={1} aria-valuemax={tutorial.steps.length} aria-valuenow={index + 1} aria-valuetext={`Step ${index + 1} of ${tutorial.steps.length}: ${step.title}`}
      data-help="Shows which step you're reading, not what you've done. Finish marks the guide as read.">
      {tutorial.steps.map((item, stepIndex) => <span key={item.id} className={stepIndex <= index ? "complete" : ""} />)}
    </div>
    <div id="learning-step-content" className="learning-step" aria-live="polite" aria-atomic="true">
      <span>Step {index + 1} of {tutorial.steps.length}</span><h3>{step.title}</h3><p>{step.body}</p>
      {step.detail ? <details key={step.id} className="learning-step-detail">
        <summary data-help="Show the finer points of this step. Reading them changes nothing.">More detail</summary>
        <p>{step.detail}</p>
      </details> : null}
      {step.tip ? <aside><strong>Tip</strong>{step.tip}</aside> : null}
    </div>
    <footer>
      <div className="learning-footer-start">
        <button type="button" className="secondary-button" disabled={index === 0} onClick={() => setIndex((value) => Math.max(0, value - 1))}
          data-help={index === 0 ? "You are on the first step. Press Next to continue, or Show this step to open its screen." : "Go back one step. Nothing on screen changes."}>Back</button>
        <button type="button" className="secondary-button learning-skip" onClick={onClose} data-help={LEARNING_SKIP_HELP}>Skip guide</button>
      </div>
      <div>
        <button type="button" className="secondary-button" onClick={showStep}
          aria-label={`Show this step: ${destinationName}`}
          data-help={`Opens ${destinationName} with this guide beside it. You pick any project or file yourself, and nothing runs until you press a button there.`}>Show this step <ArrowRight size={14} /></button>
        <button ref={nextRef} data-dialog-initial-focus type="button" className="primary-button"
          data-help={isLast ? "Mark this guide as read. No project action is run." : "Read the next step. No project action is run."}
          onClick={() => isLast ? onComplete(visibleLearningTutorials(connectorBuild, extraTutorials).length) : setIndex((value) => value + 1)}>{isLast ? "Finish" : "Next"}</button>
      </div>
    </footer>
    {practicing ? <button type="button" className="learning-expand" onClick={() => setPracticing(false)} data-help="Return this step to the full guide. Your screen, unsaved changes and files stay as they are.">Expand guide</button> : null}
  </>;

  if (minimized) return <button ref={(element) => { resumeRef.current = element; setGuideSurface(element); }} type="button" className="learning-resume secondary-button"
    onClick={() => { setMinimized(false); requestAnimationFrame(() => nextRef.current?.focus()); }}
    data-help="Resume the guide at the same step. Your screen and files don't change.">
    <BookOpen size={17} /><span>Resume guide<small>{tutorial.title} · {index + 1}/{tutorial.steps.length}</small></span>
  </button>;
  return practicing
    ? <aside ref={setGuideSurface} className="learning-dialog learning-coach" role="region" aria-label={`Guide: ${tutorial.title}`} onKeyDown={onArrow}
      style={coachPlacement ? { left: coachPlacement.left, top: coachPlacement.top, right: "auto", bottom: "auto", maxHeight: coachPlacement.maxHeight } : undefined}>{contents}</aside>
    : <LearningModal surfaceRef={setGuideSurface} onClose={onClose} onArrow={onArrow}>{contents}</LearningModal>;
}

export function LearningCenter({
  connectorBuild, extraTutorials = [], completedIds, onStart, onReplayFirstRun, replayTourRef
}: {
  connectorBuild: boolean;
  extraTutorials?: readonly LearningTutorial[];
  completedIds: readonly LearningTutorialId[];
  onStart: (id: LearningTutorialId) => void;
  onReplayFirstRun: () => void;
  replayTourRef?: Ref<HTMLButtonElement>;
}) {
  const tutorials = useMemo(() => visibleLearningTutorials(connectorBuild, extraTutorials), [connectorBuild, extraTutorials]);
  const [query, setQuery] = useState("");
  const visible = filterLearningTutorials(tutorials, query);
  const completedCount = tutorials.filter((tutorial) => completedIds.includes(tutorial.id)).length;
  const categories = [...new Set(visible.map((tutorial) => tutorial.category))];
  return <section className="pane-section compact learning-center" data-tour="tour-learning-center">
    <div className="learning-hero" data-help="Step-by-step guides. Start with The basic flow, then open a guide whenever something is new to you.">
      <div><span className="learning-eyebrow"><GraduationCap size={15} /> Help & tutorials</span>
        <h2>Learn Code Hangar one task at a time</h2>
        <p>Pick a guide. Each one is a few short steps.</p>
        <p className="learning-replay-note">{LEARNING_REPLAY_NOTE}</p></div>
      <button ref={replayTourRef} type="button" className="secondary-button" onClick={onReplayFirstRun} data-help={connectorBuild ? "Replay the short welcome tour of the main places in Code Hangar, AI assistance included. It changes nothing." : "Replay the short welcome tour of the main places in Code Hangar. It changes nothing."}><BookOpen size={15} /> Replay welcome tour</button>
    </div>
    <div className="learning-toolbar"><label><span className="visually-hidden">Find a tutorial</span>
      <input type="search" className="search-input" value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Find a tutorial…" data-help="Filter guides by title or by words inside their steps. This searches tutorial text, not your project files. Clear it to see every guide." /></label>
      <span className="learning-progress" data-help="Completed means you reached Finish in a guide. It doesn't mean its steps were done or tested on your projects.">{completedCount} of {tutorials.length} completed
        <span className="learning-progress-bar" aria-hidden="true"><span style={{ width: `${tutorials.length > 0 ? Math.round((completedCount / tutorials.length) * 100) : 0}%` }} /></span>
      </span></div>
    {categories.map((category) => <section className="learning-category" key={category}><h3>{category}</h3>
      <div className="learning-grid">{visible.filter((tutorial) => tutorial.category === category).map((tutorial) => {
        const complete = completedIds.includes(tutorial.id);
        return <button key={tutorial.id} type="button" className="learning-card" onClick={() => onStart(tutorial.id)}
          aria-label={`${complete ? "Review tutorial again" : "Start tutorial"}: ${tutorial.title}`}
          aria-describedby={`learning-card-summary-${tutorial.id}`}
          data-help={`${complete ? "Read again" : "Start"}: ${tutorial.title}. ${tutorial.steps.length} steps, about ${tutorial.minutes} minutes. Reading a guide changes nothing.`}>
          <span className="learning-card-meta">{complete ? <><CheckCircle2 size={14} /> Completed</> : <><Clock3 size={14} /> {tutorial.minutes} min</>}</span>
          <strong>{tutorial.title}</strong><small id={`learning-card-summary-${tutorial.id}`}>{tutorial.summary}</small>
          <span className="learning-card-action">{complete ? "Review again" : "Start tutorial"} <ArrowRight size={14} /></span>
        </button>;
      })}</div></section>)}
    {visible.length === 0 ? <p className="result-empty" role="status">No guide matches “{query}”. Try a word such as backup, edit or notes.</p> : null}
    <AppSupportCatalog connectorBuild={connectorBuild} />
  </section>;
}
