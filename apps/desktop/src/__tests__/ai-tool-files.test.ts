import { describe, expect, it } from "vitest";
import { aiToolFile } from "../ai-tool-files";

describe("aiToolFile", () => {
  it("recognizes Claude Code steering files (Windows or POSIX paths)", () => {
    expect(aiToolFile("C:\\proj\\CLAUDE.md")?.role).toBe("Project memory");
    expect(aiToolFile("/home/u/proj/CLAUDE.md")?.tool).toBe("Claude Code");
    expect(aiToolFile("C:\\proj\\.claude\\skills\\deploy\\SKILL.md")?.role).toBe("Skill");
    expect(aiToolFile("C:\\proj\\.claude\\agents\\reviewer.md")?.role).toBe("Subagent");
    expect(aiToolFile("C:\\proj\\.claude\\commands\\ship.md")?.role).toBe("Slash command");
    expect(aiToolFile("C:\\proj\\.claude\\settings.json")?.role).toBe("Settings & hooks");
    // Hooks run shell commands — the impact text must say so (it is the risky one).
    expect(aiToolFile("C:\\proj\\.claude\\settings.json")?.impact.toLowerCase()).toContain("shell");
  });

  it("recognizes other tools and cross-tool conventions", () => {
    expect(aiToolFile("C:\\proj\\AGENTS.md")?.tool).toBe("ChatGPT");
    expect(aiToolFile("C:\\Users\\u\\.codex\\config.toml")?.tool).toBe("ChatGPT");
    expect(aiToolFile("C:\\proj\\.cursorrules")?.tool).toBe("Cursor");
    expect(aiToolFile("C:\\proj\\.cursor\\rules\\style.mdc")?.role).toBe("Rule");
    expect(aiToolFile("C:\\proj\\GEMINI.md")?.tool).toBe("Gemini / Antigravity");
    expect(aiToolFile("C:\\proj\\.mcp.json")?.role).toBe("MCP servers");
    expect(aiToolFile("C:\\proj\\.windsurfrules")?.tool).toBe("Windsurf");
  });

  it("recognizes newer steering files, model assets and session logs", () => {
    // Claude local (git-ignored) memory — distinct from CLAUDE.md.
    expect(aiToolFile("C:\\proj\\CLAUDE.local.md")?.role).toBe("Project memory (local)");
    // Cursor's MCP config (project- or user-level).
    expect(aiToolFile("C:\\proj\\.cursor\\mcp.json")?.role).toBe("MCP servers");
    expect(aiToolFile("C:\\Users\\u\\.cursor\\mcp.json")?.tool).toBe("Cursor");
    // Local model weights are assets, not steering.
    expect(aiToolFile("C:\\models\\llama-3.1-8b.Q4_K_M.gguf")?.role).toBe("Model weights");
    expect(aiToolFile("D:\\hf\\model.safetensors")?.tool).toBe("Local models");
    // Codex session transcript (rollout).
    expect(aiToolFile("C:\\Users\\u\\.codex\\sessions\\rollout-2026-06-14T10-00-00-019d6874-29f6-7722-81f8-33b21cd1b6cc.jsonl")?.role).toBe("Saved AI conversation");
    // Aider working files fall through the config check to the catch-all.
    expect(aiToolFile("C:\\proj\\.aider.conf.yml")?.role).toBe("Config");
    expect(aiToolFile("C:\\proj\\.aider.chat.history.md")?.role).toBe("Working file");
  });

  // The Agent Skills layout stopped being Claude's alone. Counted across one real
  // machine's tool folders: six tools, 118 skill folders, and only Claude's 23
  // were recognised - so about 2,700 steering files read as ordinary files.
  it("recognizes a skill in every tool that now uses the convention", () => {
    for (const [dir, tool] of [
      [".claude", "Claude Code"], [".codex", "ChatGPT"], [".cursor", "Cursor"],
      [".gemini", "Gemini / Antigravity"], [".antigravity", "Gemini / Antigravity"],
      [".copilot", "GitHub Copilot"], [".opencode", "OpenCode"], [".agents", "Agent Skills (shared)"],
      [".hermes", "Hermes"], [".openclaw", "openclaw"], [".nemoclaw", "NemoClaw"], [".omp", "Oh My Pi"]
    ]) {
      expect(aiToolFile(`C:\\Users\\u\\${dir}\\skills\\deploy\\SKILL.md`)).toMatchObject({ tool, role: "Skill" });
    }
  });

  it("says which skill a supporting file belongs to, and which ones run code", () => {
    const reference = aiToolFile("C:\\Users\\u\\.codex\\skills\\pdf-forms\\references\\fields.md");
    expect(reference).toMatchObject({ tool: "ChatGPT", role: "Skill resource" });
    expect(reference?.impact).toContain("pdf-forms");

    // A script inside a skill executes when the skill is used; that is the one
    // the reader most needs to be told about.
    for (const file of ["fill.py", "run.mjs", "setup.ps1", "build.sh"]) {
      const script = aiToolFile(`C:\\Users\\u\\.claude\\skills\\pdf-forms\\scripts\\${file}`);
      expect(script).toMatchObject({ role: "Skill script" });
      expect(script?.impact).toContain("execute code");
      expect(script?.scope).toContain("runs code");
    }

    // A rules folder INSIDE a skill belongs to that skill; it is not a top-level
    // rule applied to the whole project, which is how it used to be labelled.
    expect(aiToolFile(".claude/skills/deploy/rules/style.md")).toMatchObject({ role: "Skill resource" });
    expect(aiToolFile(".claude/rules/style.md")).toMatchObject({ role: "Rule" });
  });

  it("recognizes the shared agent, command, rule and hook folders per tool", () => {
    expect(aiToolFile("C:\\Users\\u\\.cursor\\agents\\reviewer.md")).toMatchObject({ tool: "Cursor", role: "Subagent" });
    expect(aiToolFile("C:\\Users\\u\\.cursor\\hooks\\pre-edit.js")).toMatchObject({ tool: "Cursor", role: "Hook" });
    expect(aiToolFile("C:\\Users\\u\\.codex\\rules\\style.md")).toMatchObject({ tool: "ChatGPT", role: "Rule" });
    // Cursor's own rule format keeps its own explanation.
    expect(aiToolFile("C:\\proj\\.cursor\\rules\\style.mdc")?.impact).toContain(".mdc");
  });

  it("keeps the agent-state catch-alls for everything that is not a skill", () => {
    // A skill folder answers precisely; the rest of the tool's state still gets
    // the general label rather than nothing.
    expect(aiToolFile("C:\\Users\\u\\.hermes\\skills\\deploy\\SKILL.md")?.role).toBe("Skill");
    expect(aiToolFile("C:\\Users\\u\\.hermes\\state\\agent.db")).toMatchObject({ tool: "Hermes", role: "Agent state" });
    expect(aiToolFile("C:\\Users\\u\\.openclaw\\state\\openclaw.sqlite")?.tool).toBe("openclaw");
    expect(aiToolFile("C:\\Users\\u\\.nemoclaw\\sandboxes\\one\\log.txt")?.tool).toBe("NemoClaw");
    expect(aiToolFile("C:\\Users\\u\\.omp\\agent\\sessions\\s.jsonl")?.tool).toBe("Oh My Pi");
  });

  it("recognizes what Claude wrote down about a project", () => {
    expect(aiToolFile("C:\\Users\\u\\.claude\\projects\\C--proj\\memory\\MEMORY.md")).toMatchObject({
      tool: "Claude Code", role: "Saved memory"
    });
    expect(aiToolFile("C:\\Users\\u\\.claude\\projects\\C--proj\\memory\\MEMORY.md")?.impact).toContain("table of contents");
    expect(aiToolFile("C:\\Users\\u\\.claude\\projects\\C--proj\\memory\\port-strategy.md")?.impact).toContain("One fact");
  });

  it("returns null for ordinary files and empty input", () => {
    expect(aiToolFile("C:\\proj\\src\\main.rs")).toBeNull();
    expect(aiToolFile("C:\\proj\\README.md")).toBeNull();
    expect(aiToolFile("")).toBeNull();
    expect(aiToolFile(null)).toBeNull();
  });

  it("explains extension rule folders without relabelling ordinary Markdown", () => {
    expect(aiToolFile("C:\\proj\\.clinerules\\style.md")?.tool).toBe("Cline");
    expect(aiToolFile("C:\\proj\\.roo\\rules\\style.md")?.tool).toBe("Roo Code");
    expect(aiToolFile("C:\\proj\\.github\\instructions\\rust.instructions.md")?.role).toBe("File-specific instructions");
    expect(aiToolFile("C:\\proj\\.continue\\rules\\style.md")?.tool).toBe("Continue");
    expect(aiToolFile("C:\\proj\\.windsurf\\rules\\style.md")?.tool).toBe("Windsurf");
    expect(aiToolFile("C:\\proj\\docs\\style.instructions.md")).toBeNull();
    expect(aiToolFile(".clinerules/style.md")?.tool).toBe("Cline");
    expect(aiToolFile(".github/instructions/rust.instructions.md")?.tool).toBe("GitHub Copilot");
    expect(aiToolFile(".claude/rules/style.md")?.tool).toBe("Claude Code");
    expect(aiToolFile(".aider.conf.yaml")?.role).toBe("Config");
  });

  it("names a subagent whether its folder is singular or plural", () => {
    // Found by putting a synthetic project in front of the running app: the tree
    // badged AGENTS.md and left `.opencode/agent/helper.md` bare, because only
    // the plural spelling was matched. Claude Code writes `agents/`, OpenCode
    // writes `agent/`, and both are named in this product's own promise.
    expect(aiToolFile(".opencode/agent/helper.md")).toMatchObject({ tool: "OpenCode", role: "Subagent" });
    expect(aiToolFile(".claude/agents/reviewer.md")).toMatchObject({ tool: "Claude Code", role: "Subagent" });
    expect(aiToolFile("C:\\proj\\.opencode\\agent\\helper.md")?.role).toBe("Subagent");

    expect(aiToolFile(".opencode/command/ship.md")).toMatchObject({ tool: "OpenCode", role: "Slash command" });
    expect(aiToolFile(".claude/commands/ship.md")).toMatchObject({ tool: "Claude Code", role: "Slash command" });

    // The widening must not escape the tool folders: an `agent/` anywhere else
    // in a project is ordinary source, not a steering file.
    expect(aiToolFile("src/agent/helper.md")).toBeNull();
    expect(aiToolFile("C:\\proj\\lib\\command\\ship.md")).toBeNull();

    // And the singular form must not reach past the tool folder and steal a
    // label from a later branch: this one is a hook, not a slash command.
    expect(aiToolFile(".claude/hooks/command/pre-commit.md")?.role).toBe("Hook");
  });

  it("names a saved prompt without claiming an ordinary prompts folder", () => {
    expect(aiToolFile(".codex/prompts/refactor.md")).toMatchObject({ tool: "ChatGPT", role: "Saved prompt" });
    expect(aiToolFile("C:\\proj\\.codex\\prompts\\refactor.md")?.role).toBe("Saved prompt");

    // Plenty of projects keep their own prompts beside the source. Those are
    // documents, not steering, and must read as ordinary files.
    expect(aiToolFile("prompts/refactor.md")).toBeNull();
    expect(aiToolFile("src/prompts/refactor.md")).toBeNull();
    expect(aiToolFile("C:\\proj\\docs\\prompts\\refactor.md")).toBeNull();
  });
});
