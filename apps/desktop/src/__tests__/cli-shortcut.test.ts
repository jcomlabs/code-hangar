import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

import { CLI_SHORTCUT_COPY, cliShortcutPrimary, cliShortcutProjectHelp, cliShortcutStatus } from "../cliShortcut";
import {
  cliShortcutButtonLabel,
  cliShortcutCanOpen,
  cliShortcutHelp,
  cliShortcutOthers,
  cliToolMultipleNote,
  cliToolNameRefusal,
  cliToolOptionLabel
} from "../cliShortcutPicker";
import { ProjectCliShortcut } from "../views/ProjectCliShortcut";
import { ProjectCliToolsDialog } from "../views/ProjectCliToolsDialog";
import type { CliShortcutState, CliToolOption } from "../types";

function option(id: string, label: string, extra: Partial<CliToolOption> = {}): CliToolOption {
  return { id, label, found: true, path: `C:\\tools\\${id}.exe`, multiple: false, custom: false, chosen: true, ...extra };
}

function state(chosen: CliToolOption[]): CliShortcutState {
  const options = [
    option("codex", "Codex CLI", { chosen: false }),
    option("claude", "Claude Code CLI", { chosen: false }),
    option("opencode", "OpenCode", { chosen: false, found: false, path: null })
  ];
  for (const tool of chosen) {
    if (!options.some((candidate) => candidate.id === tool.id)) options.push(tool);
  }
  return { options, chosen, primaryId: chosen[0]?.id ?? null };
}

function render(overrides: Partial<Parameters<typeof ProjectCliShortcut>[0]> = {}) {
  return renderToStaticMarkup(createElement(ProjectCliShortcut, {
    available: true,
    state: state([option("claude", "Claude Code CLI")]),
    busy: false,
    onOpen: () => {},
    onManage: () => {},
    ...overrides
  }));
}

/** The picker as it is drawn for a project that already opens one tool. */
function pickerHtml() {
  return renderToStaticMarkup(createElement(ProjectCliToolsDialog, {
    projectId: 7,
    projectName: "linkhold3",
    initialState: state([option("claude", "Claude Code CLI")]),
    onClose: () => {},
    onChanged: () => {}
  }));
}

const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const apiSource = readFileSync(new URL("../api.ts", import.meta.url), "utf8") as string;
const viewSource = readFileSync(new URL("../views/ProjectCenterView.tsx", import.meta.url), "utf8") as string;
const dialogSource = readFileSync(new URL("../views/ProjectCliToolsDialog.tsx", import.meta.url), "utf8") as string;
const tauriSource = readFileSync(new URL("../../src-tauri/src/main.rs", import.meta.url), "utf8") as string;
const rustSource = readFileSync(new URL("../../../../crates/hangar-api/src/cli_shortcut.rs", import.meta.url), "utf8") as string;

describe("the project page offers its own tools", () => {
  it("is rendered by the project header every tab shares, not by one tab", () => {
    const header = viewSource.slice(
      viewSource.indexOf('<div className={`viewer-header'),
      viewSource.indexOf('{projectView === "files" ? (\n        <TabStrip')
    );
    expect(header).toContain("<ProjectCliShortcut");
    const shortcutAt = header.indexOf("<ProjectCliShortcut");
    // After the whole "files only" block closes, so no tab or open file can hide it.
    expect(shortcutAt).toBeGreaterThan(header.indexOf("Folder overview"));
    expect(header.slice(shortcutAt)).toContain("onOpen={(toolId) => onOpenProjectCli(selectedProject.id, toolId)}");
    expect(viewSource).toContain("import { ProjectCliShortcut } from \"./ProjectCliShortcut\";");
  });

  it("opens the project's main tool with one press", () => {
    const html = render();
    expect(html).toContain("Open Claude Code CLI");
    expect(html).not.toMatch(/<button[^>]*class="toolbar-button project-cli-main"[^>]*disabled/);
    expect(html).toContain("Claude Code CLI is your own program");
  });

  it("offers the other tools behind the caret", () => {
    const two = state([option("claude", "Claude Code CLI"), option("codex", "Codex CLI")]);
    expect(cliShortcutPrimary(two)?.id).toBe("claude");
    expect(cliShortcutOthers(two).map((tool) => tool.id)).toEqual(["codex"]);
    expect(cliShortcutButtonLabel(two)).toBe("Open Claude Code CLI");
  });

  it("asks for a tool when the project has none, and says nothing was opened", () => {
    const empty = state([]);
    const html = render({ state: empty });
    // With nothing to open there is no open button at all: the one control adds a tool, so
    // nothing can be pressed that would have nothing to start.
    expect(html).toContain(CLI_SHORTCUT_COPY.addFirst);
    expect(html).not.toContain("Open here");
    expect(html).not.toMatch(/<button[^>]*aria-label="Other command-line tools"/);
    expect(cliShortcutCanOpen(empty, true, false)).toBe(false);
    expect(cliShortcutHelp(null)).toContain("Nothing is opened yet");
  });

  it("is not pressable while a window is being opened, and can open once one is set", () => {
    const ready = state([option("claude", "Claude Code CLI")]);
    const html = render({ state: ready });
    expect(html).toContain("Open Claude Code CLI");
    expect(html).not.toMatch(/<button[^>]*class="toolbar-button project-cli-main"[^>]*disabled/);
    expect(render({ state: ready, busy: true })).toMatch(/<button[^>]*class="toolbar-button project-cli-main"[^>]*disabled/);
  });

  it("closes its menu on Escape and on a press anywhere else, like the app's other menus", () => {
    const source = readFileSync(new URL("../views/ProjectCliShortcut.tsx", import.meta.url), "utf8") as string;
    expect(source).toContain('document.addEventListener("pointerdown", onPointerDown)');
    expect(source).toContain('document.addEventListener("keydown", onKeyDown)');
    expect(source).toContain('event.key === "Escape"');
    expect(source).toContain('containerRef.current?.contains(event.target as Node)');
  });

  it("marks a tool this PC cannot find and still offers it", () => {
    const missing = state([option("opencode", "OpenCode", { found: false, path: null })]);
    expect(cliToolOptionLabel(missing.chosen[0])).toBe("OpenCode: not found on this PC");
    expect(cliShortcutCanOpen(missing, true, false)).toBe(true);
  });

  it("shows nothing at all in an edition that cannot start a program", () => {
    expect(render({ available: false })).toBe("");
    expect(cliShortcutCanOpen(state([option("claude", "Claude Code CLI")]), false, false)).toBe(false);
  });

  it("does not let the same press be made twice while a window is being opened", () => {
    expect(render({ busy: true })).toMatch(/<button[^>]*disabled/);
    expect(cliShortcutCanOpen(state([option("claude", "Claude Code CLI")]), true, true)).toBe(false);
  });

  it("says which program a name more than one program answers to would start", () => {
    const shared = option("goose", "Goose", { multiple: true, path: "C:\\native\\goose.exe" });
    expect(cliToolMultipleNote(shared)).toBe(
      "Installed more than once; Code Hangar starts C:\\native\\goose.exe."
    );
  });
});

describe("the tool list belongs to one project", () => {
  it("reads the project's tools when the open project changes, and only where they exist", () => {
    expect(appSource).toContain("void loadCliTools(selectedProjectId)");
    expect(appSource).toContain("if (!mutationAvailable || selectedProjectId == null)");
    // The previous project's tools are dropped before the next read: they must never be shown,
    // or started, for another project.
    expect(appSource).toContain("setCliShortcut(null);\n    if (!mutationAvailable || selectedProjectId == null)");
    expect(appSource).toContain("key={cliToolsTarget.id}");
    expect(apiSource).toContain('optionalCommand<CliShortcutState | null>("cli_shortcut_state", { projectId }, async () => null)');
  });

  it("gives a project's own menu that project's tools, not the open one's", () => {
    const menu = appSource.slice(appSource.indexOf("const showProjectMenu = useCallback"), appSource.indexOf("// Stable identities for the sidebar project rows"));
    expect(menu).toContain("cliToolCache[project.id]?.primaryId");
    expect(menu).toContain("setCliToolsTarget(project)");
    // The open project's tool must not decide what another project's menu says or offers.
    expect(menu).not.toContain("cliShortcutPrimaryLabel");
  });

  it("adds and removes without installing or uninstalling anything", () => {
    expect(apiSource).toContain('"cli_tool_add"');
    expect(apiSource).toContain('"cli_tool_remove"');
    // The intro stays two short sentences: Windows asks first time and on update, ticking installs nothing.
    expect(CLI_SHORTCUT_COPY.pickerIntro).toBe("Windows asks the first time each tool opens here, and again when it updates. Ticking a tool installs nothing.");
    expect(CLI_SHORTCUT_COPY.pickerIntro.split(". ").length).toBeLessThanOrEqual(2);
    expect(pickerHtml()).toContain("Ticking a tool installs nothing.");
  });

  it("gives the picker the same inner padding and footer as the other dialogs", () => {
    // reset-all-dialog carries the 12px padding and the sticky Done row; without it the title touched the edges.
    expect(pickerHtml()).toContain('class="command-dialog reset-all-dialog project-cli-dialog"');
  });

  it("lets a person type a bare command name, and refuses anything else", () => {
    expect(cliToolNameRefusal("mytool")).toBeNull();
    expect(cliToolNameRefusal("my-tool_2")).toBeNull();
    for (const bad of ["C:\\tools\\thing.exe", "codex --flag", "codex & calc", "", "   ", "codex\npause"]) {
      expect(cliToolNameRefusal(bad), bad).toContain("Nothing was added");
    }
  });

  it("looks for tools again on request", () => {
    expect(pickerHtml()).toContain(CLI_SHORTCUT_COPY.lookAgain);
    expect(dialogSource).toContain("api.cliShortcutState(projectId)");
  });
});

describe("what the shortcut promises", () => {
  it("says what Code Hangar does not do with the tool", () => {
    const help = cliShortcutHelp("Codex CLI");
    expect(help).toContain("The first time, and again after it updates, Windows asks you to confirm (No is selected by default)");
    expect(help).toContain("Opens Codex CLI in a command prompt that is already inside this project's folder");
    expect(help).toContain("No opens nothing");
    expect(help).toContain("Codex CLI is your own program");
    expect(help).toContain("including anything on the internet, is up to it");
  });

  it("tells a refusal apart from a promise", () => {
    expect(cliShortcutProjectHelp("linkhold3", "Codex CLI")).toContain("Opens Codex CLI in a command prompt that is already inside linkhold3's folder");
    expect(cliShortcutProjectHelp("linkhold3", null)).toBe(CLI_SHORTCUT_COPY.refused);
    for (const text of [CLI_SHORTCUT_COPY.refused, cliShortcutProjectHelp("p", null)]) {
      expect(text).toContain("Nothing was opened");
    }
  });

  it("never uses a word the app promised not to use", () => {
    // The app's own words never call this feature a terminal, a shell or a CLI. The tools
    // themselves may: "Codex CLI" is the tool's name .
    for (const text of Object.values(CLI_SHORTCUT_COPY)) {
      for (const banned of [/\brun\b/i, /\bexecute\b/i, /\bterminal\b/i, /\bshell\b/i, /\bCLI\b/, /\bsandbox\b/i]) {
        expect(banned.test(text), `${banned} in "${text}"`).toBe(false);
      }
    }
    for (const text of [
      cliShortcutHelp("Codex CLI"),
      cliShortcutProjectHelp("p", "Codex CLI"),
      cliShortcutStatus("Codex CLI"),
      cliToolMultipleNote({ label: "Goose", path: "C:\\g.exe" })
    ]) {
      for (const banned of [/\brun\b/i, /\bexecute\b/i, /\bterminal\b/i, /\bshell\b/i, /\bsandbox\b/i]) {
        expect(banned.test(text), `${banned} in "${text}"`).toBe(false);
      }
      // Every "CLI" in these sentences comes from the tool's own name, and nothing else.
      expect(text.replaceAll("Codex CLI", "").match(/\bCLI\b/), text).toBeNull();
    }
  });

  it("says plainly that the tool is opening, not that it opened", () => {
    expect(cliShortcutStatus("OpenCode")).toBe("Opening OpenCode in this project's folder.");
  });
});

describe("the backend contract the shortcut depends on", () => {
  it("asks for the commands the desktop app registers, and only where they exist", () => {
    for (const command of ["cli_shortcut_state", "cli_tool_add", "cli_tool_remove", "open_project_cli"]) {
      expect(apiSource).toContain(`"${command}"`);
      const registrations = tauriSource.match(new RegExp(`^\\s+${command},?$`, "gm")) ?? [];
      expect(registrations, command).toHaveLength(2);
    }
    expect(tauriSource).toMatch(/#\[cfg\(feature = "mutation"\)\]\s*#\[tauri::command\]\s*async fn open_project_cli/);
    expect(tauriSource).toMatch(/#\[cfg\(feature = "mutation"\)\]\s*#\[tauri::command\]\s*async fn cli_tool_add/);
  });

  it("offers only the tools installed on the owner's PC and never a dangerous bare name", () => {
    const listed = [...rustSource.matchAll(/^\s*\("([a-z0-9-]+)", "/gm)].map((match) => match[1]);
    // Owner decision of 27 Nov 2026: exactly these six, in this order.
    expect(listed).toEqual(["codex", "claude", "opencode", "omp", "qwen", "kimi"]);
    for (const removed of [
      "gemini", "cline", "cursor-agent", "copilot", "grok", "droid", "junie", "traecli", "jules",
      "auggie", "crush", "amp", "goose", "aider", "interpreter", "sgpt", "gptme"
    ]) expect(listed, removed).not.toContain(removed);
    for (const banned of ["agent", "cn", "i", "q", "plandex", "kiro-cli", "openhands"]) {
      expect(listed, banned).not.toContain(banned);
    }
  });

  it("is reachable from the project's own menu and from the command palette", () => {
    const menu = appSource.slice(appSource.indexOf("const showProjectMenu = useCallback"), appSource.indexOf("// Stable identities for the sidebar project rows"));
    expect(menu).toContain('id: "open-cli"');
    expect(menu).toContain("Open a tool here");
    expect(menu.indexOf('id: "show-in-explorer"')).toBeLessThan(menu.indexOf('id: "open-cli"'));
    const palette = appSource.slice(appSource.indexOf("const paletteCommands = useMemo"), appSource.indexOf("const continueSubtreeScan"));
    expect(palette).toContain('id: "open-cli"');
    expect(palette).toContain("Open a command-line tool in this project's folder");
  });

  it("keeps the tool list out of the application's startup graph", () => {
    expect(appSource).toContain('const ProjectCliToolsDialog = lazy(() => import("./views/ProjectCliToolsDialog")');
  });

  it("renders the picker for the project whose tools it shows", () => {
    const html = renderToStaticMarkup(createElement(ProjectCliToolsDialog, {
      projectId: 7,
      projectName: "linkhold3",
      initialState: state([option("claude", "Claude Code CLI")]),
      onClose: () => {},
      onChanged: () => {}
    }));
    expect(html).toContain("linkhold3");
    expect(html).toContain(CLI_SHORTCUT_COPY.pickerTitle);
    expect(html).toContain("Add a tool by its command name");
    expect(html).toContain(CLI_SHORTCUT_COPY.lookAgain);
    // The tools this project already opens are shown, and the ones it doesn't are offered.
    expect(html).toContain(CLI_SHORTCUT_COPY.chosenTitle);
    expect(html).toContain("Codex CLI");
  });
});
