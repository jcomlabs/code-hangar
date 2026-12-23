# Architecture

Code Hangar is a Windows desktop app. Its window is a React and TypeScript page inside Tauri v2. Everything that touches files, the project list or Windows is Rust. The project list (the "catalog") is one encrypted SQLite database on this PC.

This document says where things are and which part may do what. The rules that must stay true are in [Security invariants](../SECURITY_INVARIANTS.md).

## Editions

Two editions are built from this source. Cargo features decide what each one contains.

| Feature | What it adds | Built as |
|---|---|---|
| `core` (default) | Finding, reading and reviewing. No file-changing code | Tests and the browser preview |
| `mutation` | Editing, backup, move to a recovery folder, restore and delete | **Code Hangar** |
| `agent_automation` | Everything in `mutation`, plus connected AI apps, the command line, and online or local AI | **Code Hangar AI Connector** |

`local_intelligence` is a research feature. Neither edition includes it.

In the desktop app, `agent_automation` also turns on `online_ai` in `hangar-api`, which links the only network code. The MCP server uses `agent_automation` without `online_ai`, so it has no network code.

The window's page is built separately for each edition (Vite modes `offline` and `connector`), so the edition without the AI Connector doesn't carry the Connector's screens. `scripts/check-frontend-edition.mjs` checks the built files.

Both editions use the same data folder and the same catalog, and only one of them runs at a time. Opening the second one hands its request to the one already running.

## Programs

| Path | What it builds | Shipped in |
|---|---|---|
| `apps/desktop` | The desktop app. `src` is the page, `src-tauri` its Rust side | Both |
| `apps/cli` | `code-hangar.exe`, the command-line client | AI Connector |
| `apps/mcp-server` | `code-hangar-mcp.exe`, the server a connected AI app starts | AI Connector |
| `crates/hangar-mutation` | `code-hangar-elevated.exe`, a one-shot helper that makes and checks recovery copies with administrator rights, after Windows asks. It can't delete | Both |
| `crates/hangar-mutation` | `code-hangar-release-verify.exe`, which checks a release's signed manifest | Neither. Used when packaging |
| `apps/local-model-worker` | A research worker for `local_intelligence` | Neither |

## Crates

| Crate | What it does |
|---|---|
| `hangar-core` | Shared types, secret masking, and the single slot for a Windows question |
| `hangar-fs` | Walking folders, file identity, disk usage, read-only Git metadata |
| `hangar-protect` | Deciding which files are private or protected |
| `hangar-security` | Wrapping the database key with Windows, and the security status |
| `hangar-db` | The encrypted catalog: tables, migrations and queries |
| `hangar-jobs` | Background jobs |
| `hangar-discovery` | Finding projects and conversations in the AI apps' own records |
| `hangar-nav` | The folder tree, recent and pinned items, quick open |
| `hangar-preview` | Safe Markdown and file previews |
| `hangar-graph` | Links between files, models and workflows |
| `hangar-accounting` | How much space a cleanup would free, and what is shared |
| `hangar-plan` | The cleanup check and its risk report. It changes no project file |
| `hangar-mutation` | Backup, move, restore and delete. Empty without the `mutation` feature |
| `hangar-api` | The typed commands the desktop, the command line and the MCP server share |
| `hangar-agent` | The local protocol and named pipe between the command line and the desktop |
| `hangar-mcp` | The MCP server's protocol and tools |
| `hangar-appconfig` | Adding and removing Code Hangar in an AI app's settings file |
| `hangar-credentials` | Windows Credential Manager. No network client |
| `hangar-ai` | The person's AI provider and Jev. The only crate that reaches the network |
| `hangar-intelligence` | Rules for reading cleanup evidence. Advice only: it never allows a file change |
| `hangar-test-fixtures` | Invented test data and a fake credential store. Tests only |

## How data flows

```text
the page (React)
   |  typed Tauri commands
apps/desktop/src-tauri ---- Windows questions, notification area, File Explorer
   |
hangar-api
   |-- hangar-db            encrypted catalog
   |-- hangar-fs, -preview  reading files
   |-- hangar-mutation      changing files (mutation)
   |-- hangar-ai            the person's AI (AI Connector)

code-hangar.exe      -- named pipe -->  the running desktop app
code-hangar-mcp.exe  -- hangar-api -->  the catalog, and requests the running app carries out
```

**Scanning.** The person adds a folder. A scan walks it, records names, sizes, dates and file identities, and reads the text of Markdown and AI context files for search. Private and protected files and build folders are left out of the text index. A repeat scan writes only what changed. An interrupted scan keeps the last complete result.

**Reading.** Previews are read from disk when the person opens a file. Searching code files, conversations or everything also reads the files at that moment instead of indexing them.

**Changing.** For a backup, a move or a delete, the desktop builds the exact list, gets the person's confirmation, checks the facts again, and only then lets `hangar-mutation` act. A journal records each step, so an interrupted action can be settled later. [Permanent removal](PERMANENT_REMOVAL.md) covers deletes.

**AI apps.** See [What a connected AI app can do](ai-apps-reference.md) and the [Command-line reference](cli-reference.md).

## In the background

Closing the window removes the page and keeps the native program near the clock. Only **Exit** there ends it. The person can also have it start with Windows, without a window.

While it runs, it checks the folders' own metadata every 30 seconds and does a full read-only scan of one folder every 6 hours. When a scan ends, `hangar-db` compares the result with the previous one and keeps a timeline of created, changed and removed files: names, dates and sizes, not contents. An app's name beside a change means that the app knows the project, not that it made the change.

## Files opened from Windows

A file or folder can arrive from **Open with**, a file association or File Explorer's menu. A file inside a project opens in that project. Any other file opens in the **Viewer**, a separate surface that adds nothing to the project list, search or the AI apps' projects. The Viewer never shows a private file's contents.

With the `mutation` feature, the person can edit a file in the Viewer. Code Hangar keeps the previous bytes as an old copy before it writes, and checks the result afterwards. Project files are edited only through their project. The exact rules are in [Security invariants](../SECURITY_INVARIANTS.md#windows-shell-integration).

## Cloud folders

A OneDrive project can be scanned, read and searched like any other, but not backed up, moved or deleted. Code Hangar lists files that are only online, but never reads them and never makes Windows download them. If a file goes online-only between the check and the read, the read fails. Searching a cloud folder for projects stops at 8 levels, 10,000 folders or 10 seconds.

## Trust boundaries

- **The page is not trusted with files.** It has no file system or shell plugin, and its content policy allows no outside address. It can only call the typed commands. Naming a path gives no access to it. Access comes from the projects in the catalog, from what Windows Explorer or the command line handed over, from folders and conversations Code Hangar itself found in the AI apps' records, or from the person's yes in Windows.
- **Windows asks, not the page.** Deleting, moving and sending text to an online AI are confirmed in a native Windows question. The page can't answer it.
- **Connected AI apps** authenticate with their own token and are limited to their permissions and projects. A request the running app carries out later is checked again at that moment.
- **The named pipe** accepts only the same Windows account in the same session, and refuses remote connections.
- **The network** is reachable only through `hangar-ai`, only in the AI Connector's desktop app, and only to the AI services the person set up. The installed Codex app, when the person chooses it as their AI, makes its own connections.
- **The catalog** is encrypted with SQLCipher. Windows (DPAPI) protects its key for the current account.
- **AI answers are advice.** No model output allows a file change.

Another program running under the same Windows account is outside these boundaries: Windows lets it read what the person can read.

`npm run check:security` checks part of this from the source: which crates each program links, that no network crate appears outside `hangar-ai`, and that forbidden calls are absent.
