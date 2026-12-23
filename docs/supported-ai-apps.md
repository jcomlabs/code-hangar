# Which AI apps Code Hangar understands

Code Hangar reads what your AI apps leave on your PC: their project lists, their instruction files (such as AGENTS.md or CLAUDE.md) and their saved conversations. The same list is in the app, under **Which AI apps Code Hangar understands**.

Finding an app's folder doesn't prove the app is still installed or that every conversation can be read. Any folder can be added by hand, and its Markdown files read, whatever app it came from.

Code Hangar understands seven AI apps, and all of them were tested on real installs:

| App | Conversations | How it connects (AI Connector) |
|---|---|---|
| ChatGPT / Codex | Read in full | Automatically, with one click (Code Hangar writes the Codex settings file), or through the `code-hangar` command |
| Claude Code and Claude desktop | Claude Code in full; the desktop app sometimes saves only a summary | Claude Code: automatically, with one click (Code Hangar writes Claude Code's settings file), or through the `code-hangar` command. One-click Connect doesn't change the Claude desktop app's settings |
| Cursor | Read | Automatically, with one click, or through the `code-hangar` command |
| Antigravity | Read | Through the `code-hangar` command, after you pair it in Settings |
| OpenCode | Read | Through the `code-hangar` command, after you pair it in Settings |
| Oh My Pi | Read | Through the `code-hangar` command, after you pair it in Settings |
| Hermes | Read (WSL is a separate option in Add projects) | Through the `code-hangar` command, after you pair it in Settings |

Cline, Roo Code, Continue, Windsurf, Gemini CLI, Zed, VSCodium, Kilo Code, Sourcegraph Cody, VS Code, VS Code Insiders, GitHub Copilot and OpenClaw are switched off, because they were never tested on a real install with real data. Code Hangar no longer reads their project lists or conversations. It still recognises the instruction files some of them leave inside your projects. Aider isn't listed either: Code Hangar never had a reader for it, and its files open like any other project file. You can still add any folder by hand.

Any other AI tool that can run terminal commands can use Code Hangar the same way: see [Connect your AI app](connect-your-ai-app.md).
