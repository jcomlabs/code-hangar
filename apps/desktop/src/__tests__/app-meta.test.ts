import { describe, expect, it } from "vitest";
import { appMeta, conversationSourceLabel, displayAppText, projectAppMeta, projectAppMetas, sessionAppMeta, sourceAppMetas } from "../app-meta";

describe("appMeta", () => {
  it("maps known apps to canonical slug + label regardless of casing/variants", () => {
    expect(appMeta("codex")).toEqual({ slug: "codex", label: "ChatGPT" });
    expect(appMeta("ChatGPT")).toEqual({ slug: "codex", label: "ChatGPT" });
    expect(appMeta("opencode_state")).toEqual({ slug: "opencode", label: "OpenCode" });
    expect(appMeta("Oh My Pi")).toEqual({ slug: "omp", label: "Oh My Pi" });
    expect(appMeta("omp_sessions")).toEqual({ slug: "omp", label: "Oh My Pi" });
    expect(appMeta("Claude Code")).toEqual({ slug: "claude", label: "Claude" });
    expect(appMeta("claude_code")).toEqual({ slug: "claude", label: "Claude" });
    expect(appMeta("Antigravity/Gemini")).toEqual({ slug: "antigravity", label: "Antigravity" });
    expect(appMeta("gemini")).toEqual({ slug: "antigravity", label: "Antigravity" });
    expect(appMeta("Hermes/NemoClaw")).toEqual({ slug: "hermes", label: "Hermes" });
    expect(appMeta("Cline")).toEqual({ slug: "cline", label: "Cline" });
    expect(appMeta("cline_tasks")).toEqual({ slug: "cline", label: "Cline" });
    expect(appMeta("Kilo Code")).toEqual({ slug: "kilo", label: "Kilo Code" });
    expect(appMeta("kilocode.kilo-code")).toEqual({ slug: "kilo", label: "Kilo Code" });
  });

  it("names a WSL source by its app, never by a distro or user called like an app", () => {
    expect(appMeta("wsl_ubuntu_roo_hermes_sessions")).toEqual({ slug: "hermes", label: "Hermes" });
    expect(appMeta("wsl_debian_cline_openclaw_home").slug).toBe("openclaw");
    expect(appMeta("wsl_claude_dev_zed_nemoclaw_state").slug).toBe("hermes");
    expect(appMeta("wsl_ubuntu_someone_unknown_store").slug).toBe("other");
  });

  it("falls back to Other for unknown or empty values", () => {
    expect(appMeta(null)).toEqual({ slug: "other", label: "Other" });
    expect(appMeta(undefined)).toEqual({ slug: "other", label: "Other" });
    expect(appMeta("")).toEqual({ slug: "other", label: "Other" });
    expect(appMeta("some-future-ide")).toEqual({ slug: "other", label: "Other" });
    expect(appMeta("composer")).toEqual({ slug: "other", label: "Other" });
    expect(appMeta("computer_session")).toEqual({ slug: "other", label: "Other" });
  });

  it("keeps extension identity distinct from its editor and recognises workspace hosts", () => {
    expect(appMeta("cursor_cline_tasks").slug).toBe("cline");
    expect(appMeta("antigravity_roo_tasks")).toEqual({ slug: "roo", label: "Roo Code" });
    expect(appMeta("windsurf_copilot_chat").slug).toBe("copilot");
    expect(appMeta("vscode_insiders_kilo_tasks").slug).toBe("kilo");
    expect(appMeta("Visual Studio Code Insiders").slug).toBe("vscode");
    expect(appMeta("vscode_workspace_storage").slug).toBe("vscode");
    expect(appMeta("vscodium_global_state").slug).toBe("vscodium");
    expect(appMeta("pinokio_api").slug).toBe("pinokio");
    expect(appMeta("aider_history").slug).toBe("aider");
  });

  it("derives compact provider labels from scan source kinds without duplicates", () => {
    expect(sourceAppMetas(["opencode_state", "omp_sessions", "opencode_state", "known_folder"])).toEqual([
      { slug: "opencode", label: "OpenCode" },
      { slug: "omp", label: "Oh My Pi" }
    ]);
  });

  it("normalizes only the complete legacy label without duplicating technical copy", () => {
    expect(displayAppText("Codex")).toBe("ChatGPT");
    expect(displayAppText(" codex ")).toBe("ChatGPT");
    expect(displayAppText("ChatGPT Codex CLI sessions")).toBe("ChatGPT Codex CLI sessions");
    expect(displayAppText("Codex archived sessions")).toBe("Codex archived sessions");
  });

  it("names conversation stores with the glossary word, never session or transcript", () => {
    expect(conversationSourceLabel("Claude Code sessions")).toBe("Claude Code conversations");
    expect(conversationSourceLabel("WSL Ubuntu Hermes sessions")).toBe("WSL Ubuntu Hermes conversations");
    expect(conversationSourceLabel("Cursor project transcripts")).toBe("Cursor project conversations");
    expect(conversationSourceLabel("ChatGPT session index")).toBe("ChatGPT conversation index");
    expect(conversationSourceLabel("Sessions")).toBe("Conversations");
    expect(conversationSourceLabel("Codex")).toBe("ChatGPT");
    // Other stores and already-plain labels are left alone.
    expect(conversationSourceLabel("ChatGPT user skills")).toBe("ChatGPT user skills");
    expect(conversationSourceLabel("Claude Code conversations")).toBe("Claude Code conversations");
  });

  it("prefers an explicit project.app over the source", () => {
    expect(projectAppMeta({ app: "codex", source: "manual" }).slug).toBe("codex");
    expect(projectAppMeta({ app: null, source: "antigravity-workspace" }).slug).toBe("antigravity");
  });

  it("derives a session's app from its kind", () => {
    expect(sessionAppMeta({ sessionKind: "Codex", sourceKind: "codex_rollout" }).slug).toBe("codex");
    expect(sessionAppMeta({ sessionKind: "", sourceKind: "cursor_workspace" }).slug).toBe("cursor");
  });

  it("projectAppMetas returns every app for the filter (primary + others)", () => {
    const multi = projectAppMetas({ app: "antigravity", source: "registry", apps: ["antigravity", "claude", "codex"] });
    expect(multi.map((m) => m.slug).sort()).toEqual(["antigravity", "claude", "codex"]);
    expect(projectAppMetas({ app: "codex", source: "fixture", apps: ["codex", "claude"] }).map((m) => m.label)).toEqual(["ChatGPT", "Claude"]);
    // Falls back to the single primary when `apps` is absent/empty.
    expect(projectAppMetas({ app: "claude", source: "registry", apps: [] }).map((m) => m.slug)).toEqual(["claude"]);
    expect(projectAppMetas({ app: null, source: "cursor-workspace" }).map((m) => m.slug)).toEqual(["cursor"]);
  });
});
