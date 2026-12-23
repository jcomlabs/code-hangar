# UI Principles

Code Hangar should feel calm, fast and precise.

## Three-pane layout

Left: Project Navigator.

Centre: File and Context Viewer.

Right: Inspector.

## Default project tab

Context, not Cleanup.

## Navigation feel

It should feel closer to Obsidian than to an IDE.

Clicking a project should show useful context immediately.

Clicking Markdown should preview immediately.

Opening a Markdown/text file from Windows should land in Files with that file
open inside its resolved project, not in a detached document window. A path
already contained by a known project opens there directly (a paused project is
not scanned, and says so). Any other file opens directly in the Viewer: reading
the requested file is the critical path. The first preview must not wait for the
encrypted catalog to open. A known file's provisional view must be replaced by
its resolved project membership, never retained as a duplicate project, tab or
Back-history entry. Opening a file from Windows must never silently register its
parent or aggregate other projects/sessions.

The Viewer is a reader and editor for Markdown and text files outside the
person's projects. While it is open it replaces the workspace, which is hidden,
not changed: projects, tabs, the selected project, preview and Recent stay as
they were, and Exit Viewer returns to them. Its banner says plainly that nothing
is added to the list, scanned or kept in search, and offers Add its folder to my
projects, Open another file… and Exit Viewer. Editing is off until the person
turns it on for that one file; while the person types, the changes are saved as
a draft (Draft saved, Save draft, Ctrl+S) that survives a close, every change is
reviewed before it is saved to the file, each save keeps the text from before it
as an old copy, name.old.md, in Code Hangar's own old copies folder and says so
(Undo last change, Previous versions, Open the old copies folder; a Settings
switch keeps it next to the file instead, never for a file in a folder AI tools
load by themselves, and that save says why), and a file that can't be edited (read-only, text Code Hangar can't
read exactly, too long, private or protected, a link or online-only file, an old
copy of the file next to it, or an edition that only reads) says why before any
typing. UTF-16 and old 8-bit files in the PC's own code page are edited and
saved back the same way; a character the code page can't hold is named before
anything is saved. A file with more than one name warns that saving
changes it under every name. Comments and showing private files need the folder
to be one of the person's projects. Leaving with unsaved changes asks first.

An unknown folder must explain that Code Hangar does not yet know its project and
offer:

- **Viewer:** read the Markdown and text files in the selected folder without
  adding it: one level at a time, nothing scanned or added to the projects, other
  projects and AI sessions kept out of the view;
- **Automatic:** show the detected ancestor root before registering/scanning it
  and correlating local AI-app sessions;
- **Manual:** let the user choose a containing project root, validate it, then
  scan from that root.

No unknown folder is silently registered merely because it came from Explorer.

The app is designed to stay ready: optional start-at-login opens it quietly in
the Windows notification area, closing the window returns it there, and the tray
provides Open, Refresh projects now and Exit. Background freshness must not steal
focus, block an open file, or claim that a correlated app caused an observed file
change.

## Context priority

Context files must appear before ordinary files:

- README.md
- AGENTS.md
- CLAUDE.md
- GEMINI.md
- .cursorrules
- .cursor/rules/*
- .clinerules
- docs/**/*.md
- prompts/**/*.md

## Wording

Do not overstate inferred relationships.

Use confidence-aware language.

High confidence: "This workflow references this model."

Medium confidence: "This workflow very likely references this model."

Low confidence: "This may be associated with this workflow. Review before acting."

Unknown: "Code Hangar cannot classify this relationship."
