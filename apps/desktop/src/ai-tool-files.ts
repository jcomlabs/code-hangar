// Recognizes the AI-tool files coding agents generate (Claude Code, ChatGPT, Cursor,
// Gemini/Antigravity, Hermes, openclaw and a few cross-tool conventions): the "steering"
// files that actually direct the agent, plus the AI assets a user is likely to find right
// beside them — local model weights and session transcripts. Explains, in plain language,
// what each one is and its impact. Pure, offline, path-only classification — no disk reads —
// so it can label a file in the tree and the File Details panel instantly. Surfacing this is
// the whole point: a user who didn't write these files can see which ones steer the agent
// (and which run commands), and which are just large assets or session logs.

export interface AiToolFileInfo {
  /** The tool that reads this file, e.g. "Claude Code", "ChatGPT". */
  tool: string;
  /** Short role label, e.g. "Project memory", "Skill", "Subagent". */
  role: string;
  /** One plain sentence: what it does and why it matters. */
  impact: string;
  /** When/where it applies, e.g. "Always in context", "On demand", "Project". */
  scope: string;
}

function normalize(path: string): string {
  // Treat the beginning of a project-relative path as a segment boundary too.
  // The tree can pass .clinerules/style.md before an absolute path is available.
  return `/${path.replace(/\\/g, "/").replace(/^\/+/, "").toLowerCase()}`;
}

function baseName(path: string): string {
  const cut = path.lastIndexOf("/");
  return cut >= 0 ? path.slice(cut + 1) : path;
}

/** The agent tools that now share the same folder conventions. The Agent Skills
 * layout — <tool>/skills/<name>/SKILL.md — stopped being Claude's alone: measured
 * across one real machine's tool folders, six tools held 118 skill folders
 * between them and only Claude's 23 were recognised, so roughly 2,700 steering
 * files were being shown as ordinary files. Order matters only for `.antigravity`
 * before `.agents`-style prefixes; each key is matched as a whole segment. */
const AGENT_TOOL_DIRS: [string, string][] = [
  [".claude", "Claude Code"],
  [".codex", "ChatGPT"],
  [".cursor", "Cursor"],
  [".antigravity", "Gemini / Antigravity"],
  [".gemini", "Gemini / Antigravity"],
  [".copilot", "GitHub Copilot"],
  [".opencode", "OpenCode"],
  [".hermes", "Hermes"],
  [".openclaw", "openclaw"],
  [".nemoclaw", "NemoClaw"],
  [".omp", "Oh My Pi"],
  [".agents", "Agent Skills (shared)"]
];

function agentTool(p: string): { dir: string; tool: string } | null {
  for (const [dir, tool] of AGENT_TOOL_DIRS) {
    if (p.includes(`/${dir}/`)) return { dir, tool };
  }
  return null;
}

/** The folder a skill owns, so its files can say which skill they belong to. */
function skillName(p: string): string | null {
  const marker = p.indexOf("/skills/");
  if (marker < 0) return null;
  const rest = p.slice(marker + "/skills/".length);
  const cut = rest.indexOf("/");
  return cut > 0 ? rest.slice(0, cut) : null;
}

const RUNNABLE = /\.(py|mjs|cjs|js|ts|sh|bash|ps1|bat|cmd|exe)$/;

/** Identify an AI-tool steering file from its path, or null for an ordinary file. */
export function aiToolFile(rawPath: string | null | undefined): AiToolFileInfo | null {
  if (!rawPath) return null;
  const p = normalize(rawPath);
  const name = baseName(p);
  const inClaude = p.includes("/.claude/");
  const agent = agentTool(p);

  // --- Conventions shared by the agent tools (paths first, most specific) ---
  if (agent && p.includes("/skills/")) {
    const skill = skillName(p);
    const belongs = skill ? ` It belongs to the ${skill} skill` : " It belongs to a skill";
    if (name === "skill.md") {
      return { tool: agent.tool, role: "Skill", impact: `A packaged skill: instructions, and sometimes scripts, that the AI tool loads when a task matches its description.`, scope: "When needed" };
    }
    if (skill) {
      return RUNNABLE.test(name)
        ? { tool: agent.tool, role: "Skill script", impact: `A script the AI tool may run while using this skill, so this file can execute code.${belongs}.`, scope: "When needed · runs code" }
        : { tool: agent.tool, role: "Skill resource", impact: `Extra material the skill reads when it's used; the AI tool doesn't read it all the time.${belongs}.`, scope: "When needed" };
    }
  }
  // Cursor keeps its own rule format, so it answers before the shared rule branch.
  if (p.includes("/.cursor/rules/")) {
    return { tool: "Cursor", role: "Rule", impact: "A Cursor rule file (.mdc) with instructions its AI follows, sometimes only for matching files.", scope: "Project" };
  }
  // Singular as well as plural: Claude Code writes `agents/` and `commands/`,
  // OpenCode writes `agent/` and `command/`. Only the plural was matched, so an
  // OpenCode subagent showed as an ordinary file — no badge, no explanation —
  // in a tree whose whole purpose is naming the files that steer the agent.
  // Widening is safe here because the branch is already inside a recognised tool
  // folder (`agent` is non-null), so an unrelated `agent/` elsewhere in the
  // project is never reached, and the worst case is an informational label.
  // The singular form is accepted only as a DIRECT child of the tool folder
  // (`.opencode/agent/`), while the plural stays matched anywhere. Loosening the
  // singular everywhere would let `.claude/hooks/command/x.md` answer here and
  // steal the label from the hooks branch below; anchoring it to the tool folder
  // keeps that path falling through to where it belongs.
  const underTool = (folder: string) => agent != null && p.includes(`/${agent.dir}/${folder}/`);
  if (agent && (p.includes("/agents/") || underTool("agent")) && name.endsWith(".md")) {
    return { tool: agent.tool, role: "Subagent", impact: "A helper assistant the AI tool can hand a side task to. It works separately and reports back a summary.", scope: "Project" };
  }
  if (agent && (p.includes("/commands/") || underTool("command")) && name.endsWith(".md")) {
    return { tool: agent.tool, role: "Slash command", impact: "A saved prompt you run by typing /name in the AI tool.", scope: "Project" };
  }
  // A saved prompt, kept in the tool's own folder and invoked by name. Codex
  // keeps them in `.codex/prompts/`. Anchored to the tool folder like the
  // singular forms above, so a project's own `prompts/` directory — a very
  // common thing to have — is never relabelled as tool steering.
  if (agent && (underTool("prompts") || underTool("prompt")) && name.endsWith(".md")) {
    return { tool: agent.tool, role: "Saved prompt", impact: "A saved prompt for this AI tool. Whoever runs it by name gives the AI these instructions.", scope: "Project / User" };
  }
  if (agent && p.includes("/rules/") && name.endsWith(".md")) {
    return { tool: agent.tool, role: "Rule", impact: "Instructions the AI tool follows for the whole project or for matching files, even late in a long conversation.", scope: "Project / User" };
  }
  if (agent && p.includes("/hooks/")) {
    return { tool: agent.tool, role: "Hook", impact: "A command that runs by itself at set moments, such as after each edit, and can run shell commands on this PC.", scope: "Project / User" };
  }

  // --- Claude Code's own files ---
  if (inClaude && p.includes("/output-styles/") && name.endsWith(".md")) {
    return { tool: "Claude Code", role: "Output style", impact: "Replaces Claude's built-in instructions to change how it behaves. No other file here has a stronger effect.", scope: "Project" };
  }
  if (inClaude && (name === "settings.json" || name === "settings.local.json")) {
    return { tool: "Claude Code", role: "Settings & hooks", impact: "Claude Code's settings, including hooks: commands that run through the shell on events such as edits. So this file can execute code.", scope: "Project / User" };
  }
  if (inClaude && p.includes("/memory/") && name.endsWith(".md")) {
    return { tool: "Claude Code", role: "Saved memory", impact: name === "memory.md"
      ? "The table of contents for everything Claude has written down about this project. Claude reads it at the start of every conversation."
      : "One fact Claude wrote down about you or this project. Claude recalls it in later conversations when it seems relevant.", scope: "You · this project" };
  }
  if (name === "claude.md") {
    return { tool: "Claude Code", role: "Project memory", impact: "Claude reads this as the project's rules, layout and conventions, and it shapes every answer. In the project's top folder Claude always reads it; in a subfolder, only when working there.", scope: "Always read (top folder)" };
  }
  if (name === "claude.local.md") {
    return { tool: "Claude Code", role: "Project memory (local)", impact: "Your personal Claude instructions for this project. It works like CLAUDE.md, but Git ignores it, so your team doesn't get it.", scope: "Always read (top folder) · only you" };
  }
  if (name === ".claude.json") {
    return { tool: "Claude Code", role: "Project list", impact: "Claude's list of the projects it has worked in, with their settings. It gives Claude no instructions; it's how Code Hangar can tell a folder is a Claude project.", scope: "User" };
  }

  // --- ChatGPT (Codex CLI store and conventions) ---
  if (name === "agents.md" || name === "agents.override.md") {
    return { tool: "ChatGPT", role: "Agent instructions", impact: "Project instructions for ChatGPT / Codex. Several other AI tools read AGENTS.md too.", scope: "Project" };
  }
  if (p.endsWith("/.codex/config.toml")) {
    return { tool: "ChatGPT", role: "Config", impact: "Settings for ChatGPT / Codex: which model it uses, which folders it trusts and which docs it reads.", scope: "User / Project" };
  }

  // --- Cursor ---
  if (name === ".cursorrules") {
    return { tool: "Cursor", role: "Rules (legacy)", impact: "Instructions Cursor follows in this project (the older, single-file form).", scope: "Project" };
  }
  if (p.endsWith("/.cursor/mcp.json")) {
    return { tool: "Cursor", role: "MCP servers", impact: "Lists the tool servers (Model Context Protocol) Cursor connects to, which give its AI extra tools and data.", scope: "Project / User" };
  }

  // --- Gemini / Antigravity ---
  if (name === "gemini.md") {
    return { tool: "Gemini / Antigravity", role: "Project memory", impact: "Project instructions for Gemini's command-line tool and the Antigravity editor.", scope: "Project" };
  }

  // --- Cross-tool conventions ---
  if (name === ".mcp.json") {
    return { tool: "MCP (shared)", role: "MCP servers", impact: "Lists tool servers (Model Context Protocol) that give extra tools and data to any AI tool that reads this file.", scope: "Project" };
  }
  if (name === "copilot-instructions.md") {
    return { tool: "GitHub Copilot", role: "Instructions", impact: "Instructions Copilot adds to every request in this project.", scope: "Project" };
  }
  if (name === ".windsurfrules") {
    return { tool: "Windsurf", role: "Rules", impact: "Instructions Windsurf follows in this project.", scope: "Project" };
  }
  if (name === ".clinerules" || p.includes("/.clinerules/")) {
    return { tool: "Cline", role: "Rules", impact: "Instructions Cline follows in this project.", scope: "Project" };
  }
  if (p.includes("/.roo/rules/")) {
    return { tool: "Roo Code", role: "Rules", impact: "Instructions Roo Code follows in this project.", scope: "Project" };
  }
  if (p.includes("/.github/instructions/") && name.endsWith(".instructions.md")) {
    return { tool: "GitHub Copilot", role: "File-specific instructions", impact: "Instructions Copilot follows for matching files. The file's applyTo line says which files.", scope: "Matching project files" };
  }
  if (p.includes("/.continue/rules/")) {
    return { tool: "Continue", role: "Rules", impact: "Instructions Continue follows in this project.", scope: "Project" };
  }
  if (p.includes("/.windsurf/rules/") || p.includes("/.devin/rules/")) {
    return { tool: "Windsurf", role: "Rules", impact: "Instructions the editor's AI assistant follows in this project.", scope: "Project" };
  }
  if (name === ".aider.conf.yml" || name === ".aider.conf.yaml") {
    return { tool: "Aider", role: "Config", impact: "Aider's settings for this project, such as which model it uses.", scope: "Project" };
  }
  if (name.startsWith(".aider.")) {
    return { tool: "Aider", role: "Working file", impact: "Chat history or a cache Aider writes as you use it. It gives Aider no instructions, and Git usually ignores it.", scope: "Local" };
  }
  if (p.includes("/.ruler/")) {
    return { tool: "Ruler (multi-tool)", role: "Shared source", impact: "One set of instructions that Ruler copies into each AI tool's own instruction files.", scope: "Project" };
  }

  // --- Hermes / openclaw (best-effort: the app already tracks their state) ---
  if (p.includes("/.hermes/")) {
    return { tool: "Hermes", role: "Agent state", impact: "Hermes's saved state and chats (Hermes runs in WSL).", scope: "User" };
  }
  if (p.includes("/.openclaw/") || p.includes("/openclaw/")) {
    return { tool: "openclaw", role: "Agent state", impact: "openclaw's saved state and chats.", scope: "User" };
  }
  if (p.includes("/.nemoclaw/")) {
    return { tool: "NemoClaw", role: "Agent state", impact: "NemoClaw's saved state, sandboxes and chats.", scope: "User" };
  }
  if (p.includes("/.omp/")) {
    return { tool: "Oh My Pi", role: "Agent state", impact: "Oh My Pi's saved state and chats. Each chat file records the project folder it worked in.", scope: "User" };
  }

  // --- AI assets & session logs (large files a user finds beside the steering files) ---
  if (name.endsWith(".gguf") || name.endsWith(".safetensors") || name.endsWith(".ggml")) {
    return { tool: "Local models", role: "Model weights", impact: "An AI model file (often several GB) that a program such as Ollama, llama.cpp or LM Studio runs on this PC. It's data, not instructions.", scope: "Asset" };
  }
  if (name.startsWith("rollout-") && name.endsWith(".jsonl")) {
    return { tool: "ChatGPT", role: "Saved AI conversation", impact: "A saved conversation from ChatGPT / Codex: the full back-and-forth of one chat. It gives no instructions for new work.", scope: "Conversation log" };
  }

  return null;
}
