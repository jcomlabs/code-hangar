import type { LearningTutorial } from "./LearningCenter";

// The Local edition has no AI settings, so its guides never mention them
// (see scripts/check-frontend-edition.mjs).
const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";

/** Focused task guides; presentation only, never an action executor. */
export const CORE_WORKFLOW_TUTORIALS: readonly LearningTutorial[] = [
  {
    id: "drafts-and-values", category: "Understand a project", title: "Keep unsaved changes and edit single values", minutes: 6,
    summary: "Keep unsaved text, save one value at a time, sort out a file that changed, and decide what to discard.",
    destination: { kind: "project", view: "files" }, destinationLabel: "Open Files",
    steps: [
      { id: "text-or-value", title: "Edit the whole text or one value", body: "Edit text changes the whole file. Values lists single settings in supported configuration and source files.", detail: "Some complex expressions do not appear in Values: read them in Source, and use Edit text if you need to change them. Both keep your changes unsaved until you review and save them." },
      { id: "move-around", title: "Move around without losing changes", body: "Your unsaved changes stay when you switch files, or switch between Rendered and Source. The unsaved button at the top of the window lists them all.", detail: "Open one from that list to carry on. If you changed project, turn on editing again first." },
      { id: "exact-text-and-numbers", title: "Text and numbers stay exact", body: "A text value can span several lines, and its line breaks stay as they were, CRLF included. Numbers stay exactly as you type them.", detail: "That includes hexadecimal notation, underscores and long decimals where the file supports them. Review checks the new value, and Code Hangar never rounds or converts a number." },
      { id: "edit-refused", title: "If an edit is refused", body: "With mixed line breaks, some edits are refused and your text stays as it was. Select the text and type again, or check it in Source.", detail: "Use Cut and Paste instead of dragging text. Undo, redo and input methods that compose characters don't work in that field." },
      { id: "review-one-value", title: "Review one value at a time", body: "In Values, change a text, number, colour or switch, then press that row's Review. Check the difference, then press Save this value.", detail: "Your other unsaved values stay unsaved. Saving one doesn't save the rest." },
      { id: "changed-file", title: "If the file changed elsewhere", body: "Reload values reads the file again and keeps your unsaved values. If the file changed, your earlier text appears under Changes to check.", detail: "Copy what you still want into the current field, then press Discard old text… and review that field again before you save it." },
      { id: "copy-or-discard", title: "Copy or discard on purpose", body: "In the unsaved list, Copy text copies all your unsaved text, even if the file is gone. Discard and Discard values ask first and never change your files.", detail: "Earlier text under Changes to check can also be copied from its read-only box." },
      { id: "save-before-closing", title: "Save before you close", body: "Unsaved changes live only in memory, not in a file. Closing or exiting asks you to keep working or discard them.", detail: "If part of the screen fails to load, Reopen keeps your unsaved changes and lets you copy them. A full reload or a crash loses them. Every saved change has a previous version." }
    ]
  },
  {
    id: "project-removal", category: "Find and clean up", title: "Remove a project from the right places", minutes: 6,
    summary: "Tell apart your AI apps' project lists, Code Hangar's list and the files on disk, then remove only what you mean to.",
    destination: { kind: "project", view: "context" }, destinationLabel: "Choose a project",
    steps: [
      { id: "open-choices", title: "Open the removal choices", body: "Right-click the project in the sidebar. Remove from Code Hangar only takes it off the list; Remove… opens every choice. If it has notes, choose Keep them or Delete them for good.", detail: "Keep them hides your notes and comments until you add this same folder again. An example project can't keep them. Review marks are erased either way. In the Remove dialog, check the folder path and the three choices, then tick I've checked the choices above. Removing its files also needs the exact project name. Closing the dialog changes nothing." },
      { id: "lists-only", title: "Remove from lists, keep the files", body: "Remove from AI apps and Remove from Code Hangar only take the project off those lists. Your files stay where they are and keep using the same space.", detail: "Code Hangar backs up each AI app entry first, so you can restore it. Only some AI apps are supported." },
      { id: "disk-separately", title: "Removing files is a separate choice", body: "Also remove its files sends you to Review & clean for the whole project, to move them to a recovery folder or delete them. The dialog itself moves and deletes nothing.", detail: "The lists you chose stay as they are until all its files are gone and the project folder is empty.", destination: { kind: "review" } },
      { id: "delete-or-move", title: "Delete or move its files", body: "Run the whole-project cleanup check, then press Delete…, or Back up… and Move to recovery folder…; each one asks you to confirm. Moved files still use space in the recovery folder.", detail: "The Removing banner has Cancel removal if you change your mind. Cancelling a folder picker or a confirmation deletes and moves nothing.", destination: { kind: "review" } },
      { id: "read-result", title: "Read what actually happened", body: "If the delete or move stops or leaves files behind, the project stays on your lists. Read which steps finished, and never repeat either one just because the sidebar didn't update.", detail: "A warning that the screen didn't refresh doesn't mean it failed. After a complete move, Remove from lists finishes taking the project off the lists you chose. After a delete that leaves the folder empty, the project leaves those lists by itself.", destination: { kind: "review" } },
      { id: "get-it-back", title: "Get back what you removed", body: "In Recovery, AI app project lists you can restore puts a project back on an app's list; reopen that app afterwards. Moved files have their own Restore buttons.", detail: "Files you deleted don't come to Recovery: copy them back from your backup, or restore them from the Recycle Bin. Delete permanently is a separate choice, with its own check and confirmation.", destination: { kind: "recovery" } }
    ]
  },
  {
    id: "scan-maintenance", category: "Settings", title: "Keep your project folders up to date", minutes: 5,
    summary: "Re-scan, pause scanning, remove folders from Code Hangar, shrink its data file or start over, without touching your files.",
    destination: { kind: "settings", view: "folders" }, destinationLabel: "Open Project folders",
    steps: [
      { id: "find-folder", title: "Find a folder", body: "Open Settings › Project folders. Type in Find folder, or choose All, Active or Paused.", detail: "Show all folders lists the rest when the list is long. These filters only change what you see." },
      { id: "rescan", title: "Re-scan what you need", body: "Re-scan updates one folder, and Refresh projects now updates every active one in the background.", detail: "These update projects you already have; use Add projects… to find new ones. Wait for a scan to finish before you trust sizes." },
      { id: "pause-or-stop", title: "Pause scanning or stop a scan", body: "Pause scanning stops future scans of a folder, and Resume scanning turns them back on. Stop scan stops the current scan at a safe point.", detail: "Neither one removes files. A stopped scan keeps what it read, so its numbers become at least what's shown. Stop a running scan before you pause or remove its folder." },
      { id: "scan-problem", title: "When a scan didn't finish", body: "Read the scan message. Check that the folder still exists and opens, then press Re-scan.", detail: "A missing file, or a scan that didn't finish, doesn't prove that a file is unused." },
      { id: "remove-not-files", title: "Remove folders, not files", body: "Remove from Code Hangar… takes one folder off the list after you confirm; its files stay. Start over… forgets every project and restarts Code Hangar.", detail: `Start over also erases your notes, comments${connectorFrontendBuild ? ", review marks and AI settings" : " and review marks"}. You choose whether to keep Recovery, and the dialog lists exactly what's erased and what's kept. Your project folders aren't touched.` },
      { id: "shrink", title: "Shrink Code Hangar's data file", body: "After you remove projects, Shrink Code Hangar's data file frees unused space inside it. It removes nothing and never touches your files.", detail: "It doesn't scan or clean projects. Wait for any running scan to finish first." }
    ]
  },
  {
    id: "viewer-and-navigation", category: "Start here", title: "Open from Windows and find your way", minutes: 5,
    summary: "Choose Viewer or add a project, then use tabs, pins, search and the app list without mixing them up.",
    destination: { kind: "settings", view: "advanced" }, destinationLabel: "Open System",
    steps: [
      { id: "windows-setup", title: "Set up File Explorer if you want", body: "Settings › System › Windows and File Explorer can add Code Hangar to Open with and the right-click menu. Windows still picks your default app." },
      { id: "unknown-item", title: "How an unknown file or folder opens", body: "An unknown file opens straight away in Viewer. An unknown folder offers Read it in Viewer, Add it as a project or Pick the project folder myself.", detail: "While you read a file in Viewer, Code Hangar checks whether it belongs to one of your projects and moves it there if it does. Viewer adds nothing to your projects and scans nothing. To change a file in Viewer, press Edit text; each save keeps the text from before it." },
      { id: "leave-viewer", title: "Leave Viewer to see everything", body: "Viewer shows only what you opened. Press Exit Viewer to go back to your projects, or Add its folder to my projects to keep the folder.", detail: "A tool that's missing in Viewer isn't missing from Code Hangar." },
      { id: "keep-files-close", title: "Keep useful files close", body: "Inside a project, use file tabs and Pin file for files you open often. Quick open (Ctrl+P) jumps to projects and files by name.", detail: "The sidebar's Filter projects… box matches project names, folders and apps, not what's inside files.", destination: { kind: "project", view: "files" } },
      { id: "right-search", title: "Pick the right search", body: "Find (Ctrl+F) searches the file you have open. Projects › Search inside files searches the text of the project docs in the projects you choose.", detail: "Back and Forward return to earlier screens and files.", destination: { kind: "discover", view: "search" } },
      { id: "app-support", title: "Check what each app supports", body: "In Help & tutorials, open Which AI apps Code Hangar understands and type the app's name in Find an app.", detail: "Project docs, conversations and connections are listed separately for each app. Knowing an app doesn't prove it's installed, or that every custom setup can be read.", destination: { kind: "settings", view: "learning" } }
    ]
  },
  {
    id: "checks-and-comments", category: "Understand a project", title: "Check a file and keep notes", minutes: 5,
    summary: "Run a quick check, approve only project tests you recognise, know what undo covers, and add comments.",
    destination: { kind: "project", view: "files" }, destinationLabel: "Open the file",
    steps: [
      { id: "save-first", title: "Save or discard your changes first", body: "Open a file and find Check this file under it. The quick check reads the saved file, so save or discard your changes first.", detail: "Project tests appear in Edit text, because they run your project's own code." },
      { id: "quick-check", title: "Start with the quick check", body: "Quick check (runs nothing) looks at the file's structure and links. Passing it isn't the same as passing your compiler or your tests.", detail: "Read each result, including any that say Doesn't apply." },
      { id: "approve-known-command", title: "Approve only a command you recognise", body: "Project tests (runs your code) shows each command. Approve… remembers your approval, and Run… still asks you to confirm each run.", detail: "A command can change files or do things outside this file. Never approve unfamiliar code just to clear a warning." },
      { id: "undo-limits", title: "Read failures and what undo covers", body: "Command output shows what the command printed. Undo last saved change… puts back this file's previous version.", detail: "Undo covers this one file. It can't promise to undo other files or side effects the command created." },
      { id: "add-comment", title: "Add a note", body: "Project comments on Project docs, or File comments in the Details panel, keep notes on the selected item. Type your note and press Add comment.", detail: "Check which project, folder or file is selected first. Comments are stored encrypted on this PC.", destination: { kind: "project", view: "context" } },
      { id: "note-target", title: "Keep each note's target clear", body: "A comment on the project isn't a comment on each of its files. Deleting a comment never deletes a file.", detail: "Check the author and the target before you tidy up notes.", destination: { kind: "project", view: "context" } }
    ]
  }
];
