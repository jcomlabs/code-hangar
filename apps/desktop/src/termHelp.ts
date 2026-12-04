// Hover explanations for words a newcomer may hesitate over, shown with <Term>.
// One entry per concept, in the glossary's words (docs/voice-and-terms.md,
// "Hover help on words"). Each one says what the word means here, then its
// limit, in at most two sentences. Both editions load this file, so it never
// names an AI feature: the AI Connector's own terms sit in its own screens.

export const TERM_HELP = {
  // Projects › Overview
  firstScan: "The first time Code Hangar read this project's folder. Changes from before that aren't listed here.",
  usedWith: "The AI apps that work with this project. It doesn't say which app made a change.",
  lastReviewed: "The last time you pressed Mark as reviewed in a project's What changed tab. Only AI work newer than that shows here.",

  // Review & clean
  privateAndProtected: "Files that look like they hold passwords or keys, such as .env, or match the built-in protection rules. Their contents stay hidden, and Delete leaves them unless you tick them.",
  spaceYouCouldFree: "A rough estimate of the space you'd get back. It leaves out shared, private and protected files, and it isn't known until the link check is done.",
  filesElsewhere: "Files outside this project whose only known link is inside it. Deleting or moving here doesn't touch them, so check them separately.",
  linkCheck: "Code Hangar works out which files link to which before anything can be deleted, backed up or moved. Until it's done, an empty list doesn't mean none.",
  notFullyScanned: "The scan stopped before it finished this folder, so the real sizes and counts may be larger.",
  filesToBackUpAndMove: "The exact files a backup and move would handle. It's not the space estimate: private and protected files are included, after a warning.",
  sharedFiles: "Files another project, or a cache your whole PC uses, also uses. They stay where they are and aren't counted as space you could free.",
  filesThatWouldBreak: "Files that link to something here. They would be left with a broken link if it were deleted or moved.",
  gitNotes: "Signs of Git work that may not be saved in a commit yet, read from the project's own Git folder. Code Hangar never changes Git.",
  recoveryFolder: "A folder you choose where moved files wait. Nothing is deleted: you can restore them from Recovery, and they still use space there.",
  checkedCopy: "After copying, Code Hangar reads each copy back and compares it with the original. The backup is done only when every copy matches.",
  keptAsOneItem: "Folders such as node_modules or .git that the scan counts as one item, without listing the files inside. Nothing in them is deleted unless you tick it below.",

  // Recovery
  restorable: "Files in the recovery folder that you can put back, counted on every page, plus AI app project lists. Recovery shows up to 80 files at a time.",
  restorableThisPage: "Files in the recovery folder that you can put back, counted on this page only. Recovery shows up to 80 files at a time.",
  safetyArchive: "An extra copy Code Hangar makes and tests before it deletes a file permanently. It's always kept and still uses space, and Code Hangar has no button to restore from it.",
  needsSafetyArchive: "Code Hangar must make and test a safety archive before it can delete these. Windows asks for permission once; saying no deletes nothing.",
  mustStay: "Files that can't be deleted permanently right now. They stay in the recovery folder; See why they must stay… gives the reason for each.",
  pastActions: "A record of every backup, move, restore and delete Code Hangar has done, kept on this PC. Reading it changes nothing.",

  // What changed
  sources: "What changed reads your AI conversations, Git, and reviews you saved earlier. If one couldn't be read, the list may be incomplete.",
  git: "Git is a tool many projects use to keep track of file versions. Code Hangar only reads it on this PC and never changes it.",
  markedReviewed: "Mark as reviewed remembers where you stopped, so next time only newer AI work shows. It never approves code or changes files."
} as const;

export type TermHelpKey = keyof typeof TERM_HELP;
