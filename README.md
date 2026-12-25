# Code Hangar

**A glorified:**
- **Markdown reader and editor**
- **text search** through the docs, code, AI conversations, text files and databases of your projects
- **explorer** for your AI projects
- **cleaner** for what AI coding tools leave on your disk

**Local, free and open source.**

- It isn't a code editor, but you can fix a file in it, one change at a time, with a way back.
- It isn't an AI course, but it helps you read and understand what the AI wrote.
- It isn't an AI agent or a chat client, but your AI apps can use it, and it shows you what they did.
- It never cleans on its own: every deletion starts from a project you added and ends with your confirmation.

> **Built with AI coding agents, by an AI enthusiast,** to manage the projects those agents leave on the disk. The code was written with Claude and Codex and checked by a large automated test suite; nobody outside the project has audited it. See [known issues](KNOWN_ISSUES.md).

> **Status: early preview (0.1.3). Windows only, for now.** Expect rough edges and changes before 1.0. Both editions are free and Apache-2.0.

![A short tour of Code Hangar with its example projects: Overview, Project docs, Files and a cleanup check](docs/assets/demo.gif)

---

## What it does

1. **Read Markdown, in and out of your projects.** Markdown (`.md`) is the plain-text format AI tools and developers use for notes, READMEs and instructions such as `AGENTS.md` or `CLAUDE.md`. Every project's Markdown opens in a reader with rendered and source views, links between documents and a table of contents. Code Hangar can also open `.md` files from File Explorer ("Open with") and add an "Open in Code Hangar" entry for files and folders. A file that isn't in any project opens in the Viewer, which reads it without adding it to your projects or your searches.

2. **Search inside your projects.** Find words in your project docs instantly, then go as deep as you need: code files, the AI conversations Code Hangar can read, however long they are, or the other text files and databases of your projects. Folders that tools usually fill by themselves are left out unless you tick them in: installed libraries like node_modules, compiled output like target or build, and caches. They mostly hold copies of code that exists elsewhere, so searching them finds the same lines over and over and can make the search many times longer. If you keep work of your own in a folder with one of those names, tick it in. Deep searches read your files live, run in the background with a Stop button, and never read private or protected files. Searching everything can take hours on a big disk, and Code Hangar tells you before it starts. Very large searches have limits, listed in the [known issues](KNOWN_ISSUES.md).

3. **Open your command-line AI tools in the right folder.** Pick the CLI you want for your project (Codex CLI, Claude Code CLI, OpenCode, Oh My Pi, Qwen Code or Kimi Code, or another one you add by its command name), and it opens in a command prompt that is already inside the project's folder, with no hunting for it in File Explorer. Windows asks you to confirm the first time for each tool in each project, and again whenever the tool updates (you can turn that off).

4. **Clean up dead projects and folders, with guard rails.** Code Hangar only deletes what it has scanned and checked. A dead folder that isn't part of your projects can be scanned and added for the sole purpose of cleaning it up. A cleanup check shows what belongs only to that folder, what else uses it, and which files hold secrets such as passwords, keys and `.env` files. Then you choose:
   - **Back up, then delete:** copy the files to a folder you choose, even on another drive, then delete them.
   - **Send to the Recycle Bin.**
   - **Delete permanently, no backup.**
   - **Move to a recovery folder:** made after a backup. Nothing is deleted yet: Recovery puts the files back in their place when you ask, or deletes them for good later.

   A delete leaves the files Code Hangar recognises as private where they are, unless you tick them for that delete. A backup made for a delete copies only the ones you ticked; a move to a recovery folder, and the backup made for it, include them after a warning. Files other projects use, files that are open and everything in an `.ssh` folder always stay, and every step asks for your confirmation.

5. **See what your AI tools did.** Code Hangar finds your projects and their sessions: the conversations you had with each AI app about them (Claude Code, Codex/ChatGPT, Cursor, Antigravity, OpenCode, Oh My Pi and Hermes, also inside WSL when you turn that on). It then shows what changed since you last looked: files created, edited or removed, with the Git history beside them.

   Seeing Git changes needs Git for Windows installed. Code Hangar only reads your repositories: it never commits, pushes or changes a branch. The one way to lose a project's Git history here is a cleanup where you tick **Include the Git history** yourself.

6. **Read and fix code carefully.** Code is shown with highlighting and plain-language notes about what each file and folder is for. When something needs fixing, change one thing at a time: Code Hangar shows the exact change first and keeps the previous version until you delete it, so you can go back.

### What is never deleted

- Anything you didn't add to your projects, scan, review and confirm.
- Files another project uses, files that are open, and everything in an `.ssh` folder.
- Files Code Hangar recognises as private (such as `.env`, keys and password files), unless you tick them for that one delete.
- Anything, by an AI on its own: an AI app can only ask. Nothing is deleted until you say yes in Windows, which shows what will be deleted and how many files that is.

### Opening files and folders

Code Hangar starts as a fast project explorer: open a Markdown/text file or a project folder from Windows File Explorer and move through the right project without changing tools. A file inside a known project opens there immediately; any other file opens immediately in the Viewer, a reader and editor for Markdown and text files outside your projects: nothing is added to your list, scanned or kept in search, and editing stays off until you turn it on for that one file. Unknown folders ask whether to read them in the Viewer, find the nearest project folder automatically, or use a folder you choose. Code Hangar then links that project with the work OpenCode, Oh My Pi, Claude Code, ChatGPT, Cursor, Antigravity and Hermes left across your disk, entirely on your computer.

### Only in Code Hangar AI Connector

Code Hangar AI Connector adds the features below. None of them needs the internet: point it at a local AI model on your PC (for example in LM Studio or Ollama), and connected AI apps talk to Code Hangar locally, keeping your data private. Code Hangar connects to the internet only if you set up an online AI service, and it tells you before the first connection.

7. **Learn to read and review code, with help.** **Explain** describes a file in plain words; **Review code** lists the risks and possible mistakes worth checking in it. You see the exact request before anything is sent.

8. **A second opinion when you're not sure.** Code Hangar explains what a folder holds and what else depends on it, and can ask an AI whether it can be touched. That AI can be Jev, a model made for this kind of decision that answers Yes, No or "Check this yourself" with how sure it is, or any general AI you set up, including a local AI model on your PC. Jev is entirely optional: you can get it online from services such as TypeSafe and OpenRouter, or from any other address that serves it, with your own key. The answer is advice only. You still decide, and you still confirm.

9. **Let your AI apps work with Code Hangar, safely.** Connected AI apps (through MCP) and command-line AI tools can read the projects you give them and ask Code Hangar to act. They can never give themselves more permissions, changes stay off until you turn them on, moves and deletes always wait for your yes, and you can remove their access at any time.

## Two editions

Code Hangar comes in two editions, built from the same code. Both are free and Apache-2.0; neither is a paid tier. They're two separate apps, not an add-on: install the one you want, or both. Both use the same local data, so you can switch at any time without losing anything. Only one can be open at a time.

| Edition | What's in it | Internet |
|---|---|---|
| **Code Hangar** | Points 1 to 6: reading Markdown, searching, opening command-line tools, cleanup with Recovery, seeing what your AI tools did, careful fixes. No AI inside. | Never connects: it has no network code of its own, for people who want that guarantee. No account, no telemetry. |
| **Code Hangar AI Connector** | Everything in Code Hangar, plus points 7 to 9: Explain and Review code, a second opinion, and connected AI apps. | Off by default. A local AI model on your PC needs no internet. The first time you use an online AI service you set up, Code Hangar asks you once. From then on it connects when you ask it to, and only to the services you set up. |

In both editions an AI's answer is advice only: it never authorises a file change by itself.

A command-line tool you open, or a project check you run, is your own program: it runs with your permissions and may use the internet on its own, even in Code Hangar without the AI Connector.

Code Hangar reads the conversations of Cursor, Claude Code, Codex, Antigravity, OpenCode, Oh My Pi and Hermes directly, tested on a real PC. Other AI apps aren't listed until they are tested the same way. See the [supported apps catalogue](docs/supported-ai-apps.md).

To connect an AI app, see [Connect your AI app](docs/connect-your-ai-app.md). To set up Code Hangar's own AI, including one that runs on your PC, see [Set up Code Hangar's own AI](docs/set-up-code-hangar-ai.md).

### Let your AI tools use Code Hangar (AI Connector only)

Connected AI apps (through MCP) and command-line AI tools (through `code-hangar`, a small command that comes with the AI Connector) can use Code Hangar much as you do, in the projects you give them: read and search them, including what's inside files, see what changed, run a cleanup check, scan, back up, edit files (the old version is kept), write notes and comments, and change most settings.

Some things always wait for you:
- Moving or deleting files, and deleting Code Hangar's own data: Windows asks you, at once or after you open the request in the request list, as you choose.
- Deleting for good from a recovery folder, or deleting a backup: an app can ask, and the request waits under **Permanent deletes AI apps asked for** until you decide. If you turn on **Let AI apps delete permanently (dangerous)**, Windows asks you about each one at once instead.
- Reading a private file, such as `.env`: Windows asks, naming the app and where the contents will go. You can allow one file once, or a project's private files until you close Code Hangar's window. Files in `.ssh` folders stay hidden.
- Running a program: Windows asks every time for tests or a build, and the first time for a command-line tool in a project. It warns that Code Hangar can't watch or undo what the program does.

An AI tool can never change its own permissions, approve its own requests or change which AI Code Hangar uses, and Code Hangar never shows it a key. Changes stay off until you turn on "Let AI apps make changes" (writing comments has its own switch), and "Pause all AI changes" stops both at once. Reading what you allowed goes on. Every action is recorded in the activity log.

The link between the AI app and Code Hangar stays on your PC. What the app does with what it learns depends on the app and the AI model it uses.

To set it up, see [Connect your AI app](docs/connect-your-ai-app.md). For every command, see the [CLI reference](docs/cli-reference.md).

## Safety

Cleanup is built to be hard to get wrong and easy to undo:

- **Back up first, if you want.** "Back up, then delete" removes nothing until every file has a checked copy in the folder you chose, and that copy stays until you delete it yourself in Recovery. Deleting with no copy is a separate choice: you confirm it and the exact number of files.
- **Undo when you need to.** Files moved to a recovery folder go back from Recovery, after you confirm in Windows. Files sent to the Recycle Bin can be restored from Windows until it's emptied.
- **Checked again just before.** Right before deleting, every file must still be the same file you reviewed: same size, same date, same content. Files another project uses and files that are open always stay, and private files stay unless you ticked them. A delete leaves links and online-only files where they are; a backup or a move refuses a list that has them.
- **Deleting for good is never hidden.** Recovery shows what can be deleted for good. Each batch is confirmed on its own, and Code Hangar keeps a safety archive of what it deletes from a recovery folder, as proof: it can't put files back from it for you. Deleting a backup has its own confirmation, has no archive, and can remove your last copy. Anything it can't handle stays in Recovery with the reason.
- **Honest about disk space.** Code Hangar tells you how much space you'll get back on each drive, and suggests keeping the safety archive on another drive for big cleanups.
- **Recorded if interrupted.** Every step of a move or a delete is written down first. If your PC or the app stops halfway through a move, Code Hangar checks what happened the next time it opens, and puts the files back when it can prove that's safe. Anything it isn't sure about stays listed for you to look at. It never continues a delete on its own: it shows you what was deleted and what wasn't.

These guarantees are checked by a set of tests that try to break them (crashes, interrupted restores, name clashes, missing copies) before every release.

## Privacy & security

Code Hangar is local-first by design:

- **No account and no telemetry.** Code Hangar (without the AI Connector) has no internet code of its own: no updates, no reports, no online help. Project checks and command-line tools you choose to run are your own programs and may use the internet. In the AI Connector, Code Hangar connects only to the AI services you set up, and only when you ask it to.
- **Encrypted on your disk.** Code Hangar's list of your projects is stored encrypted, with a key tied to your Windows account.
- **Private files stay hidden.** The files Code Hangar recognises as private, such as `.env` and key files, aren't shown, searched or sent to an AI unless you choose to reveal them, and a request to an AI stops when a secret is found in it. It can miss one, so read the request before you send it.
- **Support files carry no personal data.** The diagnostics file you can send for help holds versions, safety facts, start times, totals, the state of each AI app reader and your PC's processor threads and memory: never project or file names, paths, conversations, code or keys.
- **Every delete needs your yes.** Each delete is tied to the exact list and number of files you reviewed. An AI app can only ask: nothing is deleted until you say yes in Windows.

See [`SECURITY.md`](SECURITY.md) and [`SECURITY_INVARIANTS.md`](SECURITY_INVARIANTS.md) for the full security model.

## Install

Download the edition you want from the [Releases page](https://github.com/jcomlabs/code-hangar/releases) and run its installer. It installs for your Windows user only and needs no admin rights.

- `Code-Hangar_x.y.z_x64-setup.exe` is **Code Hangar**: everything from points 1 to 6, with no AI and no internet use of its own.
- `Code-Hangar-AI-Connector_x.y.z_x64-setup.exe` is **Code Hangar AI Connector**: everything in Code Hangar, plus Jev, the general AI (which can also use your ChatGPT sign-in through Codex) and connected AI apps. It uses the internet only for the AI services you set up.

Both editions use the same encrypted data, so you can install either, or both, and switch later without losing anything.

**Windows will warn you.** The installers are not signed with a paid certificate yet, so Windows shows "Windows protected your PC". Choose **More info**, then **Run anyway**. When Code Hangar asks for permission to delete files for good, Windows shows "Unknown publisher"; that's expected. If Smart App Control is on, Windows blocks the installer with no "Run anyway", so Code Hangar can't be installed on that PC until its releases are signed; see [Known issues](KNOWN_ISSUES.md).

**Check your download.** Each release comes with a `SHA256SUMS` file. In PowerShell, run `Get-FileHash '.\Code-Hangar_0.1.3_x64-setup.exe' -Algorithm SHA256`, with the name of the file you downloaded, and compare the result with the line for that file. If you'd rather not trust a download at all, [build it from source](#build-from-source).

Each installer asks whether to add Code Hangar to **Open with** for Markdown files (`.md`, `.markdown`, `.mdx`), and whether to add **Open in Code Hangar** for text files and folders. Both are optional and can be changed later in **Settings › System › Windows and File Explorer**. Windows doesn't let an installer choose your default app, so if you say yes to Markdown, Code Hangar opens Windows' Default Apps and the final choice is yours.

**Closing the window doesn't quit Code Hangar.** It keeps running in the tray, near the clock, so your project list stays up to date; choose **Exit Code Hangar** in the tray menu to quit. **Start quietly with Windows** (in the same Settings card) also starts it there when you sign in. While in the tray it uses very little: every 30 seconds it checks whether your project folders changed, and every six hours it fully rechecks one project, slowly and in the background. It only reads: it never edits, uploads or changes anything.

**OneDrive projects can be read and searched, but not cleaned up.** Code Hangar never makes OneDrive download anything: files that are online only are listed as "Online-only file (not downloaded)" and their contents aren't read or searched. To include them, choose **Always keep on this device** in File Explorer, then scan the project again. Code Hangar never changes those OneDrive settings itself.

> Windows only for now. WSL projects are catalogued from Windows; there is no native Linux/macOS build yet. **Want Mac or Linux?** Give a thumbs-up to the "Mac and Linux" issue on the [issue tracker](https://github.com/jcomlabs/code-hangar/issues). At 100 votes, work on the port starts: that's a promise.

## Build from source

Requires Windows, Rust stable, Node 24, the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) and [Strawberry Perl](https://strawberryperl.com/), which the encrypted project list needs to build.

```powershell
npm ci
cd apps/desktop
npx tauri build --no-bundle --features mutation -- --locked
```

The program is `code-hangar-desktop.exe` in the repository's own `target\release` folder: Code Hangar without an installer. In a build of your own, **Delete permanently** in Recovery doesn't work, because it runs only in a signed release. [`docs/PACKAGING.md`](docs/PACKAGING.md) explains how the AI Connector and both installers are built.

## Development

```powershell
npm ci
npm run dev                                           # the interface in a browser, with example projects
npm --workspace apps/desktop run tauri:dev:mutation   # the desktop app
npm run check                                         # types, interface tests and the privacy and security checks
```

[`CONTRIBUTING.md`](CONTRIBUTING.md) lists the Rust tests. The maintainer runs every check on a Windows PC before a release. The GitHub Actions workflow in this repository runs only when someone starts it by hand.

Architecture and internals: [`docs/architecture.md`](docs/architecture.md) and [`SECURITY_INVARIANTS.md`](SECURITY_INVARIANTS.md). Instructions for AI coding agents working on this repository: [`AGENTS.md`](AGENTS.md).

Contributions should start with [`CONTRIBUTING.md`](CONTRIBUTING.md). Dependency
and asset provenance is recorded in [`SOURCES.md`](SOURCES.md) and
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

## No warranty

Code Hangar is provided as is, with no warranty of any kind, as the [Apache License 2.0](LICENSE) says in sections 7 and 8. It can move and delete files when you tell it to. The author is not responsible for lost data or any other damage from using it. Keep backups of anything you can't afford to lose.

## License

Licensed under the [Apache License 2.0](LICENSE).

Code Hangar is an independent project. It isn't affiliated with or endorsed by the makers of the AI apps, services and other products it names; their names and marks belong to them.
