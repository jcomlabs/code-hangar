# Connect your AI app to Code Hangar

With **Code Hangar AI Connector**, the AI app you already use (Claude, Cursor, Codex and others) can work with Code Hangar: look at your projects, see what changed, check what a cleanup would affect, and ask Code Hangar to do things for you. You decide which projects it sees and what it may do, and anything that can't be undone waits for your yes.

## Set it up

1. Open **Settings › AI assistance › Connect a supported AI app**.
2. Choose the projects the app may see. It sees none until you add them.
3. Press **Connect** next to your app. Code Hangar adds itself to the app's settings, after backing that file up, and changes nothing else in it. One-click Connect works for Claude Code, Cursor and ChatGPT (the Codex app); see [Which AI apps Code Hangar understands](supported-ai-apps.md).
4. Restart the AI app. Code Hangar now appears in its list of tools.

**Your app isn't in the list?** Any AI app that can run terminal commands can use Code Hangar through the `code-hangar` command instead. Pair it once in **Settings › AI assistance › Use Code Hangar from the command line**, choosing its projects and what it may do. It then has the same abilities and follows the same rules. Every command is in the [CLI reference](cli-reference.md).

To change which projects an app sees, disconnect it and connect it again. To remove its access, press **Disconnect** (or **Remove access** for a command-line tool).

## What the app can do

Once connected, the app can **read** what you can read in the projects you gave it: files and folders, what's inside files, what changed, cleanup checks and comments. Private files, such as `.env` or keys, stay hidden until Windows asks you and you say yes.

Turn on **Let AI apps make changes** and it can also do what you do in its projects: add and scan folders, back up files, edit files (the old version is always kept), put files back from a recovery folder, and change settings, except its own permissions.

## What always waits for you

- **Moving or deleting files**, and deleting Code Hangar's own data. You confirm with a Windows question or in Code Hangar's request list, as you choose under **Where AI requests go**. Before a delete, Windows shows you the exact list.
- **Deleting for good** from a recovery folder, or deleting a backup. The app can ask, and these requests wait under **Permanent deletes AI apps asked for** until you decide. You delete the whole list at once.
- **Reading a private file**, such as `.env`. Windows asks first, naming the app.
- **Running a program.** Windows asks every time for a project check, such as tests or a build, and the first time for a command-line tool in a project. It warns that Code Hangar can't watch or undo what the program does.
- **Keys.** Code Hangar never shows the app a key. When it needs one, Windows' own key window opens for you to type it.

A delete the app asks for always leaves files with secrets, files other projects use and files that are open. The app can never change its own permissions or approve its own requests.

## Your controls

- **Pause all AI changes** stops every change at once. The app can still read.
- **Let AI apps write comments** lets it add comments and edit its own, never yours.
- **Let AI apps delete permanently (dangerous)** makes Windows ask about each permanent delete straight away, instead of keeping them in the list. It's off by default, and Code Hangar recommends leaving it off.

Everything an app does is recorded in the activity log.

## Where your data goes

The link between the AI app and Code Hangar stays on your PC. What the app does with what it learns depends on the app and the AI model it uses: if that AI runs online, the app may send it there.

Code Hangar's own AI (Explain, Review code and Jev) is a separate thing, with its own settings: see [Set up Code Hangar's own AI](set-up-code-hangar-ai.md).

## Good to know

- **The app can read with Code Hangar closed, but changes need it open.** If Code Hangar is closed, the app is told to open it first.
- **The app's settings file holds its access key.** Connect only apps you trust, and disconnect the ones you no longer use.
- **After you change an app's permissions, restart the app.** Some apps keep the old list of tools until they restart. Code Hangar still refuses anything the new permissions don't allow.
- **After Start over, connect your apps again.** Start over erases Code Hangar's data, including the apps' access.
