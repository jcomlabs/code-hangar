/** Product support, distinct from whether a local store was found on this PC. */
export interface AppSupport {
  id: string;
  label: string;
  context: string;
  discovery: string;
  sessions: string;
  sessionCoverage: "structured" | "best-effort" | "none";
  managedConnection: boolean;
}

export const APP_SUPPORT: readonly AppSupport[] = [
  { id: "codex", label: "ChatGPT / Codex", context: "AGENTS.md and .codex/config.toml", discovery: "Its saved project lists, and its active and archived tasks on this PC.", sessions: "Reads its saved conversations and links each one to the project folder the app recorded.", sessionCoverage: "structured", managedConnection: true },
  { id: "claude", label: "Claude Code and Claude desktop", context: "CLAUDE.md, .claude rules, skills and commands", discovery: "Claude Code's project list and saved conversations, plus the conversation files the Claude desktop app keeps on this PC.", sessions: "Reads Claude Code conversations in full. For the desktop app, sometimes only a summary is saved on this PC. Chats kept only online aren't read.", sessionCoverage: "structured", managedConnection: true },
  { id: "cursor", label: "Cursor", context: ".cursorrules and .cursor/rules", discovery: "Folders you opened in Cursor, its saved project conversations and its Composer chats.", sessions: "Reads Composer chats and saved conversations. Empty chats, and chats with no known folder, are labelled as such, not hidden.", sessionCoverage: "structured", managedConnection: true },
  { id: "antigravity", label: "Antigravity", context: "GEMINI.md", discovery: "Its project list, the folders you opened, its brain folder and its saved conversations.", sessions: "Reads its saved conversations. Missing or unsupported parts are labelled.", sessionCoverage: "structured", managedConnection: false },
  { id: "opencode", label: "OpenCode", context: "Shared project instructions and Markdown", discovery: "Project folders, extra Git working folders and the conversations the app saves on this PC.", sessions: "Reads supported conversations the app saved, up to Code Hangar's size limits.", sessionCoverage: "structured", managedConnection: false },
  { id: "omp", label: "Oh My Pi", context: "Shared project instructions and Markdown", discovery: "Saved conversation details and the project folders recorded with them.", sessions: "Reads supported saved messages. Its log files aren't listed as separate conversations.", sessionCoverage: "structured", managedConnection: false },
  { id: "hermes", label: "Hermes / NemoClaw", context: "The agent's saved state, skills and settings files", discovery: "The places the agent keeps its state, conversations and sandboxes. Looking inside WSL is a separate option in Add projects.", sessions: "Reads Hermes conversations and other supported agent chats. They appear under Agent chats when you include them in Add projects.", sessionCoverage: "structured", managedConnection: false }
];

export type AppSupportPcValidation = "live" | "catalog";

const LIVE_PC_APP_IDS = new Set([
  "antigravity",
  "claude",
  "codex",
  "cursor",
  "hermes",
  "omp",
  "opencode"
]);
// Every card above is tested on a real install. Switched off on 27 Nov 2026 and not in
// APP_SUPPORT at all (see RETIRED_APPS in crates/hangar-discovery): Cline, Roo Code,
// Continue, Windsurf, Gemini CLI, Zed, VSCodium, Kilo Code and Sourcegraph Cody (never
// tested on a real install), then VS Code, VS Code Insiders, GitHub Copilot and OpenClaw
// (installed, but never tested on real data). Aider is not listed either (it never had a
// reader; its files open like any other project file).

export function appSupportPcValidation(id: string): AppSupportPcValidation {
  return LIVE_PC_APP_IDS.has(id) ? "live" : "catalog";
}

export function appSupportValidationCopy(id: string): string {
  switch (appSupportPcValidation(id)) {
    case "live":
      return "Yes. Tested on a real install.";
    default:
      return "Not confirmed on a real install. Code Hangar recognizes the app from its known file formats.";
  }
}

export const APP_SUPPORT_PC_NOTICE =
  "Finding an app's folder doesn't prove you used its AI: a folder can stay behind after you uninstall the app. Each app below says whether it was tested on a real install.";

export function matchingAppSupport(query: string): readonly AppSupport[] {
  const terms = query.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
  return APP_SUPPORT.filter((app) => {
    const text = `${app.label} ${app.context} ${app.discovery} ${app.sessions} ${appSupportValidationCopy(app.id)}`.toLocaleLowerCase();
    return terms.every((term) => text.includes(term));
  });
}
