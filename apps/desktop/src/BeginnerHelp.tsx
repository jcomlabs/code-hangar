import { memo, useContext } from "react";

import { FileActionsHelpContext } from "./fileActionsHelp";
import { HelpPopover } from "./ui";

const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";

type ConceptEntry = { readonly title: string; readonly paragraphs: readonly [string, string] };

// Settings › AI assistance exists only in the AI Connector edition. The Local
// bundle gets a neutral entry, so it never describes AI features it doesn't have
// (see scripts/check-frontend-edition.mjs and base-ai-cleanliness.test.ts).
const AI_ASSISTANCE_HELP: ConceptEntry = connectorFrontendBuild
  ? {
      title: "AI assistance",
      paragraphs: [
        "In Settings › AI assistance, set up General AI to explain your code. For advice before removing files, open Second opinion. Under Who answers? choose Off, Jev or General AI. Connected AI apps has its own settings for access to your projects.",
        "Explain with AI and Second opinion show you exactly what will be sent before it leaves this PC, except on buttons marked (sends now). Connected AI apps see details of the projects you choose; what they do with them depends on the app and the AI model it uses. An AI's answer is advice only. A connected app changes files only if you turn on Let AI apps make changes, and a move or delete always waits for your confirmation."
      ]
    }
  : {
      title: "AI assistance",
      paragraphs: [
        "This version of Code Hangar has no AI features of its own. It only reads what your AI tools saved on this PC.",
        "This version never uses the internet, and reading your projects never changes their files."
      ]
    };

// The Local bundle has none of the Connector-only screens below, so it carries a
// neutral entry in their place and never names their AI features.
const NOT_IN_THIS_VERSION_HELP: ConceptEntry = {
  title: "Not in this version",
  paragraphs: [
    "This version of Code Hangar doesn't include this part. It only reads what your AI tools saved on this PC.",
    "This version never uses the internet, and reading your projects never changes their files."
  ]
};

const CLI_PAIRING_HELP: ConceptEntry = connectorFrontendBuild
  ? {
      title: "Code Hangar CLI",
      paragraphs: [
        "Pair a CLI profile lets the installed code-hangar command, used by the AI tools on this PC, ask Code Hangar about the projects you tick. It works only while Code Hangar is open, and Windows asks you to confirm first.",
        "Its access key goes straight into Windows Credential Manager and is never shown here. The CLI can run a cleanup check and place a request for your review, but it can't approve or carry one out. Remove access stops it at once."
      ]
    }
  : NOT_IN_THIS_VERSION_HELP;

const CONNECT_APP_HELP: ConceptEntry = connectorFrontendBuild
  ? {
      title: "Connect a supported AI app",
      paragraphs: [
        "A supported AI app, such as Claude or Cursor, can ask Code Hangar about the projects you choose. You pick those projects first.",
        "The app can read those projects as Code Hangar shows them, file contents included, but private files such as .env or keys stay hidden unless you say yes. It can't change anything unless you turn on Let AI apps make changes. The link between the AI app and Code Hangar stays on this PC. What the app does with what it learns depends on the app and the AI model it uses."
      ]
    }
  : NOT_IN_THIS_VERSION_HELP;

const JEV_HELP: ConceptEntry = connectorFrontendBuild
  ? {
      title: "Jev",
      paragraphs: [
        "Jev is an AI service that answers Yes, No or Check this yourself about removing files and says how sure it is. In Second opinion, choose Jev under Who answers? to see Where Jev runs.",
        "Jev's keys are saved in Windows Credential Manager, separate from General AI's. Jev never moves or deletes files: its answer is advice only, and you still confirm every action yourself."
      ]
    }
  : NOT_IN_THIS_VERSION_HELP;

const SECOND_OPINION_HELP: ConceptEntry = connectorFrontendBuild
  ? {
      title: "Second opinion",
      paragraphs: [
        "Before you remove files, you can ask Jev or the General AI you use for Explain with AI for advice. Choose who answers by default or leave it Off.",
        "You see what will be sent before you ask. Every file action still waits for your confirmation."
      ]
    }
  : NOT_IN_THIS_VERSION_HELP;

const FILE_COMMENTS_HELP: ConceptEntry = connectorFrontendBuild
  ? {
      title: "File comments",
      paragraphs: [
        "File comments are your notes on a file, saved encrypted on this PC. Adding, editing or deleting a comment never changes the file itself.",
        "Code Hangar never sends comments anywhere, but connected AI apps you allow can read them and add notes of their own, marked AI. You confirm before any comment is deleted."
      ]
    }
  : {
      title: "File comments",
      paragraphs: [
        "File comments are your notes on a file, saved encrypted on this PC. Adding, editing or deleting a comment never changes the file itself.",
        "Comments are never sent anywhere, and you confirm before one is deleted. A file can have comments once Code Hangar adds it to its list, when the project finishes scanning."
      ]
    };

const PROJECT_COMMENTS_HELP: ConceptEntry = connectorFrontendBuild
  ? {
      title: "Project comments",
      paragraphs: [
        "Project comments are your notes on the whole project, saved encrypted on this PC. A note on one file goes under File comments in the Details panel instead.",
        "Code Hangar never sends comments anywhere, but connected AI apps you allow can read them and add notes of their own, marked AI. You confirm before any comment is deleted."
      ]
    }
  : {
      title: "Project comments",
      paragraphs: [
        "Project comments are your notes on the whole project, saved encrypted on this PC. A note on one file goes under File comments in the Details panel instead.",
        "Comments are never sent anywhere, and adding or deleting one never changes your files. You confirm before a comment is deleted."
      ]
    };

// Concept help ("?") follows the interface wording contract: one word per concept, and
// every label or path quoted here must match the screen character for character.
// Each entry keeps exactly two paragraphs (beginner-usability.test.ts).
export const BEGINNER_HELP = {
  whatChanged: {
    title: "What changed",
    paragraphs: [
      "What changed lists the edits your AI tools recorded in their conversations, plus the changes Git can see in the project files.",
      "It isn't a full history: edits made by other programs or commands can be missing. An empty list means none were recorded, not that nothing changed. Opening it changes nothing."
    ]
  },
  evidence: {
    title: "Where What changed reads from",
    paragraphs: [
      "What changed reads three sources on this PC: your AI conversations, Git, and reviews you saved earlier. It runs nothing.",
      "“All sources read” means every source could be opened. “Some sources couldn’t be read” means the list may be missing changes, and the source that failed is named."
    ]
  },
  git: {
    title: "Git",
    paragraphs: [
      "Git keeps a history of a project's files on this PC. A commit is a named snapshot. A branch is a separate line of work that can be joined back later.",
      "Git makes AI work much easier to check and undo, so it's worth using. Code Hangar only reads Git here; it does not commit, push or change branches."
    ]
  },
  lineChanges: {
    title: "Added and removed lines",
    paragraphs: [
      "A comparison shows the text before and after a change. Green + lines were added, red - lines were removed, and plain lines are nearby text.",
      "It shows what changed, not whether the change is right. Read the request next to it, or use Check this file, when you need to be sure."
    ]
  },
  aiConversations: {
    title: "AI conversations",
    paragraphs: [
      "An AI conversation is a chat your AI tool (Claude, Codex, Cursor…) saved on this PC. It can hold your request, the AI's reply and the file edits it made.",
      "What changed uses the edits recorded in them. A conversation counts for this project when the folder it worked in matches, so the link isn't certain."
    ]
  },
  reviewPoint: {
    title: "Mark as reviewed",
    paragraphs: [
      "Mark as reviewed remembers where you stopped. Next time, New since you last reviewed shows only the AI work that came after.",
      "It never approves code, makes a Git commit or changes a file. If some conversations couldn't be read, an empty list isn't proof that nothing is new."
    ]
  },
  context: {
    title: "Project docs",
    paragraphs: [
      "Project docs are the files that explain a project: README, AGENTS.md, CLAUDE.md, docs, prompts and rules. Code Hangar shows them first.",
      "Built-in rules pick them, so not every .md file counts. Opening one only reads it. Private or protected docs are listed, with their contents hidden."
    ]
  },
  fileTree: {
    title: "File tree",
    paragraphs: [
      "The file tree shows the project's folders and files. Open a folder to see inside, or click a file to read it here. Nothing is run.",
      "Package caches such as node_modules may be tucked away so your own files stand out. Private and protected files are listed, with their contents hidden."
    ]
  },
  source: {
    title: "Rendered and Source",
    paragraphs: [
      "Rendered shows a file formatted, the way it's meant to be read. Source shows its exact text with line numbers, including code and formatting marks.",
      "Switching views never changes the file. Editing is a separate switch, and it stays off until you turn it on for the project."
    ]
  },
  space: {
    title: "Space on disk",
    paragraphs: [
      "Space on disk is what the files really take up on the drive. Total file size adds up their sizes. The two can differ, for example for compressed files.",
      "Until a scan finishes, sizes are “at least”. Shared files and caches are counted once, and neither number says what's safe to delete."
    ]
  },
  connections: {
    title: "File links",
    paragraphs: [
      "A link is when one file points to another, like a Markdown link or a workflow that names a model file. File links shows the ones Code Hangar found.",
      "A link is a hint, not permission to delete anything. Links Code Hangar couldn't follow to a file are marked so you can check them."
    ]
  },
  models: {
    title: "Model files",
    paragraphs: [
      "A model file holds what an AI learned, such as a checkpoint, LoRA, VAE, GGUF or ONNX file. It's data an AI tool loads, not source code.",
      "Code Hangar guesses the kind of model from its file type and folder. If no workflow names it, another tool may still use it, so it's only a lead."
    ]
  },
  workflows: {
    title: "AI workflows",
    paragraphs: [
      "A workflow is a saved recipe for an AI tool, such as the steps to make an image. It can name the models it needs, and Code Hangar reads those names.",
      "If a model name is missing or unclear, the recipe is worth a look. Code Hangar never runs the workflow, downloads a model or fixes the link for you."
    ]
  },
  caches: {
    title: "Package caches",
    paragraphs: [
      "Package caches are libraries and build files your tools downloaded or built, such as node_modules or .venv. They can usually be downloaded again, but not always.",
      "Several projects or tools often share them. Code Hangar groups them to keep lists short, and leaves shared, private or protected files out of the space you could free."
    ]
  },
  sessions: {
    title: "AI conversations",
    paragraphs: [
      "A conversation shows under a project when the folder it worked in matches a project you added. Chats that match none are under Without a project.",
      "The link comes from folder paths, so it isn't certain. Opening a conversation only reads it, and secrets stay hidden unless you show them. Big conversations open on their newest part, and you can load the rest."
    ]
  },
  safeManage: {
    title: "Review & clean",
    paragraphs: [
      "A cleanup check shows what a project shares, what depends on it and what's private, before you decide anything. Checking changes nothing.",
      "Delete files in Review & clean to free up space. If you're not sure yet, move them to a recovery folder instead, then restore them or delete them later in Recovery."
    ]
  },
  scan: {
    title: "Project folders and scans",
    paragraphs: [
      "A project folder is a folder you, or Find projects, added. A scan reads the names, sizes and dates of its files, and the text of its project docs so Search inside files can find them. It skips private and protected files, never runs or changes anything, and nothing leaves your PC.",
      "“Changed since last scan” and “Not scanned yet” clear after a re-scan. “Folder not found” means the folder was moved, renamed or deleted outside Code Hangar."
    ]
  },
  inventory: {
    title: "Code Hangar's list",
    paragraphs: [
      "Code Hangar keeps its own list of your projects and their files: names, folders, sizes and dates, plus the text of project docs. It's a list, not a copy, and not a backup.",
      "Scanning updates the list; it never runs or changes your projects. Removing something from the list never touches your files."
    ]
  },
  protected: {
    title: "Private and protected files",
    paragraphs: [
      `A private file looks, by its name or place, like it holds passwords or keys, such as .env. Protected files match rules built into Code Hangar. Both keep their contents hidden: no preview, no search${connectorFrontendBuild ? ", never sent to AI" : ""}.`,
      `Their names and sizes still show, and they aren't counted in the space estimate. If you back up and move, they're included, and you're warned first. Deleting in Review & clean always leaves them in place. Show contents never turns on editing${connectorFrontendBuild ? " or sending to AI" : ""}.`
    ]
  },
  references: {
    title: "Links and files that would break",
    paragraphs: [
      "A link is when one file points to another. Files that would break link to something here, and would be left with a broken link if it went.",
      "Links are hints: they don't prove a file is safe or unsafe to remove. While the link check is still running, an empty list doesn't mean none."
    ]
  },
  recover: {
    title: "Recovery",
    paragraphs: [
      "Recovery lists the files you moved to a recovery folder, grouped by project, and AI app project lists you removed a project from. Backups and past actions are listed too.",
      "Restore moves files back to where they were. Code Hangar never overwrites a file that's already there. Delete permanently removes moved files for good. This can't be undone in Code Hangar. Safety archives and your backup are kept. Files you delete in Review & clean don't come here."
    ]
  },
  backup: {
    title: "Backups and recovery folders",
    paragraphs: [
      "A backup copies the files to a folder you pick, and Code Hangar checks every copy. Then Review & clean can delete the originals from the project, or move them into a recovery folder. A backup and a recovery folder both keep using disk space.",
      "Restore puts moved files back. Delete permanently removes them from the recovery folder. This can't be undone in Code Hangar. Safety archives and your backup are kept. Keep your own backups too."
    ]
  },
  duplicates: {
    title: "Possible duplicates",
    paragraphs: [
      "Possible duplicates are files with the same size and the same beginning. Compare every byte to be sure they're identical.",
      "Identical doesn't mean unneeded. Where each copy lives, which project uses it and what links to it still matter."
    ]
  },
  unreferenced: {
    title: "Files with no known links",
    paragraphs: [
      "Nothing in your projects points to these files, as far as Code Hangar can tell. Only media, model and data files inside added projects are listed.",
      "That's a hint, not proof: another program may still need them. Package caches and project docs are left out, and this is never a list of files to delete."
    ]
  },
  forgotten: {
    title: "Forgotten projects",
    paragraphs: [
      "A forgotten project is one you've added that looks left alone, for example not opened in Code Hangar, no project docs, no Git, or a name like old, draft or test.",
      "Each reason is a lead, not advice to delete. Only projects already in your list are checked, so it says nothing about folders that moved."
    ]
  },
  versions: {
    title: "Previous versions",
    paragraphs: [
      "Before Code Hangar saves a change to a file, it keeps a copy of how the file was. That copy is a previous version, and it covers that one file.",
      "Restoring one shows the comparison first and saves the current file before replacing it. It refuses if the file changed in an unexpected way."
    ]
  },
  projectChecks: {
    title: "Check this file",
    paragraphs: [
      "Quick check (runs nothing) looks at a file's structure and links without running anything. Project tests (runs your code) run your project's own test commands.",
      "Project tests run without a sandbox, with time and memory limits, and only after you approve the exact command. Your code can still change things, so read the command every time."
    ]
  },
  localAutomation: {
    title: "Manual setup",
    paragraphs: [
      "Manual setup lets another program on this PC ask Code Hangar about your projects. You copy a connection address and an access key into that program.",
      "The key works like a password. It's shown once, but it isn't one-time: it works until you remove access. Choose what the tool may do and which projects it may see, starting small."
    ]
  },
  searchInside: {
    title: "Search inside files",
    paragraphs: [
      "Search inside files looks for words in your project docs, such as README, AGENTS.md and files in docs folders. Code Hangar saved their text when it scanned them. Click Search more… to also read code files, AI conversations or everything in your projects; that takes longer.",
      "Other files, private and protected files, and files over 1 MB aren't searched, so no results isn't proof the words aren't anywhere. Searching changes nothing."
    ]
  },
  findProjects: {
    title: "Find projects",
    paragraphs: [
      "Find all my projects looks at the project lists and conversations your AI apps keep on this PC. Projects you clearly worked on are added for you. Nothing is sent anywhere.",
      "Other folders that look like projects wait as suggestions until you add them. Reading stops at size limits, so if one is missing, try Search a folder or drive."
    ]
  },
  guides: {
    title: "Help & tutorials",
    paragraphs: [
      "Each guide walks through one task, step by step. Show this step opens the screen the step talks about; it never presses anything for you.",
      "Guides only explain; they change nothing. The Guide button at the top opens the guide for the screen you're on, and you can replay the welcome tour here."
    ]
  },
  freeSpace: {
    title: "Free up space",
    paragraphs: [
      "Delete frees the space in the project. Back up, then delete copies the files to a folder you choose and checks every copy first. Delete permanently, no backup keeps no copy, and those files can't be restored.",
      "Move puts the files in a recovery folder instead, after a backup, so you can restore them or delete them later in Recovery. Private and protected files stay in place when you delete, and nothing happens until you confirm."
    ]
  },
  appLists: {
    title: "AI app project lists",
    paragraphs: [
      "AI apps such as Claude or Cursor keep their own list of your projects. When you remove a project from those apps, Code Hangar backs up each app's list first.",
      "Restore puts the project back on the app's project list. It restores no files, so reopen the app afterwards to see it."
    ]
  },
  pastActions: {
    title: "Past actions",
    paragraphs: [
      "Past actions lists the backups, moves, restores, deletes and Recycle Bin sends Code Hangar has done on this PC, and how each one ended.",
      "It's a record only, and reading it changes nothing. Open backup folder and Open Recycle Bin show where the files went, while they're still there."
    ]
  },
  deletePermanently: {
    title: "Delete permanently",
    paragraphs: [
      "Delete permanently removes copies that are already in the recovery folder, never your project. Before it deletes anything, Code Hangar makes a safety archive, an extra copy it tests first.",
      "This can't be undone in Code Hangar. Safety archives and your backup are kept, and they keep using space. You see the exact list and confirm before anything is deleted."
    ]
  },
  appearance: {
    title: "Appearance & startup",
    paragraphs: [
      "Appearance & startup changes how Code Hangar looks: text size, spacing, contrast and motion. Light or dark is the Light/Dark switch in the top bar.",
      "Startup and navigation picks the screen Code Hangar opens on and which panels show. None of these choices change your files."
    ]
  },
  advanced: {
    title: "System",
    paragraphs: [
      "System shows which version of Code Hangar you have and what it can do on this PC. Speed and PC use sets how hard big scans work your PC: Balanced, Faster or Maximum (uses all CPU).",
      "A support file is a small file for whoever helps you troubleshoot. Code Hangar never puts project names, paths, file contents or conversations in it. No safety rule changes here."
    ]
  },
  recentFileChanges: {
    title: "Recent file changes",
    paragraphs: [
      "Recent file changes lists files added, edited or deleted in your project folders, noticed while Code Hangar was running. It keeps file names and dates, not what's inside the files.",
      "Changes from before a project's first scan aren't listed. “Used with” names the apps that work with the project, not the one that made the change. Refresh only reloads the list."
    ]
  },
  projects: {
    title: "Projects",
    paragraphs: [
      "Projects lists the project folders you added, or that Find projects added for you. Click one to read its docs and files and see what changed.",
      "The filter box searches project names, folders and apps, not what's inside files. Opening a project only reads it."
    ]
  },
  whatToCheck: {
    title: "What to check",
    paragraphs: [
      "What to check picks what the cleanup check looks at: Whole project, or just the file that's open. The check reads Code Hangar's list, not your files.",
      "Checking changes nothing, and Stop ends a check early. Save report… writes the findings to a file you choose and changes nothing else."
    ]
  },
  nextStep: {
    title: "What to do next",
    paragraphs: [
      "What to do next suggests one step, worked out from the counts in this check. It's a suggestion, not an instruction, and nothing happens unless you press a button.",
      "Files with no known links looks for files in this project that nothing points to. That's a hint, not proof that they're unused, so check them before you remove anything."
    ]
  },
  fileDetails: {
    title: "File details",
    paragraphs: [
      "File details shows where the open file is, its type and its size, from Code Hangar's list. More file and Git details adds its headings, links and Git branch.",
      "Reading these details never changes the file. Private and protected files show their name and size here, with their contents hidden."
    ]
  },
  exploreFile: {
    title: "Explore this file",
    paragraphs: [
      "Explore this file has checks for the open file, such as Find duplicate files and Check what links here. Each one only reads, and starts only when you press it.",
      "Finding no duplicates or no links doesn't prove a file is safe to delete. Check if in use works only in versions of Code Hangar that can back up and move files."
    ]
  },
  linksHere: {
    title: "Files that link here",
    paragraphs: [
      "Files that link here lists the files in this project that point to the open one, such as a Markdown link or a workflow that names it.",
      "Press Check what links here to fill it in, with the full count and how sure Code Hangar is. When the file is open in File links, the links already found show here on their own. Finding no links doesn't mean the file is safe to delete."
    ]
  },
  overview: {
    title: "Overview",
    paragraphs: [
      "Overview is the first page: your projects, New AI work to review, Recent file changes, the Largest projects by space on disk, and the Scan status of your project folders.",
      "Click a project to read its docs and files, or open What changed for its latest AI work. Nothing on this page changes your files."
    ]
  },
  storageOverview: {
    title: "Storage overview",
    paragraphs: [
      "Storage overview has two tabs. Model files looks for large model files that nothing in your projects links to, plus possible duplicates. Projects by location groups your projects by the folder they're in.",
      "Find model files reads Code Hangar's list only, and nothing is moved or deleted here. A model with no known links is a hint, not proof it's unused: another program may still need it."
    ]
  },
  linksInOpenFile: {
    title: "Links in the open file",
    paragraphs: [
      "Links in the open file lists what the open file links to and which files link to it, plus its own links that point at a missing file or match several files.",
      "Links inside documents are checked one file at a time, when you open the file here, so Links and files to check above doesn't count them. A broken link is a hint to check, and nothing here changes the file."
    ]
  },
  viewer: {
    title: "Viewer",
    paragraphs: [
      "Viewer opens a file or folder from outside your projects, for example a Markdown file opened from File Explorer. Reading it changes nothing, and nothing it opens is added to Code Hangar's list.",
      "Where this version can change files, Edit text lets you edit. Your changes are kept as a draft in Code Hangar's own folder while you type, so closing a tab keeps them. The file changes only after you press Review change and save."
    ]
  },
  technicalDetails: {
    title: "Technical details",
    paragraphs: [
      "Technical details shows facts you rarely need: the file's Status, its Node ID in Code Hangar's list, the Preview limit, whether the text was Cut short and whether Contents shown is on.",
      "System error is the Windows error number when the file couldn't be read. In use says whether another program probably has the file open. Reading these changes nothing."
    ]
  },
  systemVersion: {
    title: "This version",
    paragraphs: [
      "This version lists what this copy of Code Hangar can do on your PC: its Version, whether it can make File changes, whether it uses the Internet, whether Other programs can connect, and how Private files are treated.",
      "These are facts read from the running app, not settings, so nothing here can be changed. In the detailed view, Technical details shows the same report in Code Hangar's own words, for support."
    ]
  },
  windowsIntegration: {
    title: "Windows and File Explorer",
    paragraphs: [
      "Windows and File Explorer has optional links for your Windows account only: Offer Code Hangar for Markdown files, Add to the right-click menu and Start quietly with Windows.",
      "None of them change your project files or make Code Hangar a default app: Windows still decides that in Default Apps. You can turn each one off here at any time."
    ]
  },
  speedAndPcUse: {
    title: "Speed and PC use",
    paragraphs: [
      "Speed and PC use sets how hard big scans work your PC. Check this PC reads its processor and memory, so each speed can show how many parallel readers it uses.",
      "Balanced, Faster or Maximum (uses all CPU) applies to big scans started from now on, and stays until you change it. A faster speed finishes sooner but leaves less of your PC for other programs."
    ]
  },
  supportFile: {
    title: "Support file and word list",
    paragraphs: [
      "A support file is a small file for whoever helps you troubleshoot: your version, safety settings, totals and PC specs. Project names, paths and file contents are always left out, and you pick where it's saved.",
      "Words Code Hangar uses gives short meanings for the words you see on screen, such as project folder and recovery folder. Reading it changes nothing."
    ]
  },
  runningTasks: {
    title: "Running tasks",
    paragraphs: [
      "While Code Hangar is busy, a button at the top of the window says how many things are running or waiting, such as a scan, a backup, a move or a file being saved. Open it to see each one, how long it has run and what it waits for.",
      `Stop is offered only where the work can stop safely, and it asks first when stopping leaves the work part done. A file being saved can't be stopped halfway, so it says why instead. ${connectorFrontendBuild ? "Requests from AI apps and Windows questions show" : "A Windows question shows"} where to answer.`
    ]
  },
  fileComments: FILE_COMMENTS_HELP,
  projectComments: PROJECT_COMMENTS_HELP,
  cliPairing: CLI_PAIRING_HELP,
  connectApp: CONNECT_APP_HELP,
  jev: JEV_HELP,
  secondOpinion: SECOND_OPINION_HELP,
  aiAssistance: AI_ASSISTANCE_HELP
} as const satisfies Record<string, ConceptEntry>;

export type BeginnerHelpConcept = keyof typeof BEGINNER_HELP;

const FILE_ACTIONS_OFF_HELP: ConceptEntry = {
  title: "Not in this version",
  paragraphs: [
    "This version of Code Hangar doesn't include file actions, so it never backs up, moves, restores or deletes files. Your files stay as they are.",
    "Reading your projects never changes their files. A cleanup check in Review & clean still shows what removing files would affect."
  ]
};

/**
 * What a "?" says when this copy has no file actions. Review & clean keeps its
 * cleanup check, so it keeps its own title; the rest describe screens or steps
 * this copy doesn't have, so they get the neutral entry.
 */
export const FILE_ACTIONS_OFF_HELP_ENTRIES = {
  safeManage: {
    title: "Review & clean",
    paragraphs: [
      BEGINNER_HELP.safeManage.paragraphs[0],
      "This version of Code Hangar doesn't include file actions, so Review & clean never backs up, moves or deletes files. The check only shows what removing them would affect."
    ]
  },
  recover: FILE_ACTIONS_OFF_HELP,
  backup: FILE_ACTIONS_OFF_HELP,
  freeSpace: FILE_ACTIONS_OFF_HELP,
  deletePermanently: FILE_ACTIONS_OFF_HELP,
  appLists: FILE_ACTIONS_OFF_HELP,
  pastActions: FILE_ACTIONS_OFF_HELP
} as const satisfies Partial<Record<BeginnerHelpConcept, ConceptEntry>>;

/** The entry a "?" shows, following what this copy can do at run time. */
export function conceptHelpEntry(concept: BeginnerHelpConcept, fileActionsAvailable: boolean | null): ConceptEntry {
  if (fileActionsAvailable === null && concept in FILE_ACTIONS_OFF_HELP_ENTRIES) {
    return {
      title: "File actions",
      paragraphs: ["Code Hangar hasn't confirmed which file actions are available.", "Review & clean can still show what removing a project would affect."]
    };
  }
  if (fileActionsAvailable === false && concept in FILE_ACTIONS_OFF_HELP_ENTRIES) {
    return FILE_ACTIONS_OFF_HELP_ENTRIES[concept as keyof typeof FILE_ACTIONS_OFF_HELP_ENTRIES];
  }
  return BEGINNER_HELP[concept];
}

export const ConceptHelp = memo(function ConceptHelp({ concept }: { concept: BeginnerHelpConcept }) {
  const entry = conceptHelpEntry(concept, useContext(FileActionsHelpContext));
  return (
    <HelpPopover title={entry.title} compact>
      {entry.paragraphs.map((paragraph) => <p key={paragraph}>{paragraph}</p>)}
    </HelpPopover>
  );
});
