// Hover explanations (<Term>) for the AI Connector's own words. Only the
// Connector's screens import this file, so the Local edition never carries these
// names (scripts/check-frontend-edition.mjs checks the built files). The shared,
// AI-free explanations are in src/termHelp.ts.

export const CONNECTOR_TERM_HELP = {
  secondOpinion: "Advice from Jev or General AI before you remove files. It never moves or deletes anything, and you see exactly what will be sent first.",
  linkHold: "When a link (a junction or symbolic link) points back to the folder being cleaned, Code Hangar keeps every file in the list. Only your own decision here can pass it, never an AI answer.",
  findings: "What the cleanup check found: what else uses the files, what's shared, what's private and what wasn't fully scanned. Never what's inside your files.",
  cliProfile: "A named access for the code-hangar command that AI tools on this PC can use. It sees only the projects and does only what you tick here.",
  extraPermissions: "Switches for what connected apps may change. Both are off by default, and every request still waits for your approval here."
} as const;
