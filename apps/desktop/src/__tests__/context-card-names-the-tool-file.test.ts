import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { aiToolFile } from "../ai-tool-files";

/**
 * "Start with these documents" described every file by `contextGroup`, a coarse
 * backend bucket. It calls everything under `.claude/` "Agent instructions" —
 * so a slash command and a skill both read as instructions — and a saved prompt
 * under `.codex/prompts/` falls through to "Additional context", because that
 * rule tests only the start of the path while its sibling for `commands/` tests
 * the middle too.
 *
 * The File Details panel, on the same screen, called those same files "Claude
 * Code · Slash command" and "ChatGPT · Saved prompt". One window, one file, two
 * answers — and the coarse one is the one read first.
 *
 * Fixed in the card rather than in the backend bucket on purpose: the tool
 * knowledge base already holds these rules and is already tested. Teaching the
 * database the same thing a second time is how the last drift started.
 */
const view = readFileSync(new URL("../views/ProjectHomeViews.tsx", import.meta.url), "utf8") as string;

describe("the context card names what the file actually is", () => {
  it("prefers the tool role over the coarse group", () => {
    expect(view, "the card no longer consults the tool knowledge base").toContain(
      "const toolRole = aiToolFile(file.path)?.role"
    );
    expect(view).toContain("{toolRole ?? file.contextGroup} · {pathLabel}");
  });

  it("still falls back to the group for files no tool claims", () => {
    // An ordinary doc has no tool role, so the bucket is all there is — and it
    // has to keep showing, or those cards lose their only description.
    expect(aiToolFile("docs/architecture.md")).toBeNull();
    expect(aiToolFile("package.json")).toBeNull();
    expect(view, "the fallback is what keeps ordinary files described").toContain("?? file.contextGroup");
  });

  it("has a role for every tool file the QA stage puts on disk", () => {
    // These are the seven conventions the synthetic stage writes, one per tool.
    const expected: Record<string, string> = {
      ".claude/agents/reviewer.md": "Subagent",
      ".claude/commands/ship.md": "Slash command",
      ".claude/skills/release-notes/SKILL.md": "Skill",
      ".codex/prompts/refactor.md": "Saved prompt",
      ".cursor/rules/style.mdc": "Rule",
      ".github/copilot-instructions.md": "Instructions",
      ".opencode/agent/helper.md": "Subagent"
    };
    for (const [path, role] of Object.entries(expected)) {
      expect(aiToolFile(path)?.role, `${path} has no role, so its card falls back to the bucket`).toBe(role);
    }
  });
});
