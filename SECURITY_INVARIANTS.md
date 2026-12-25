# Security Invariants

This is the list of what must stay true in Code Hangar. A change that breaks one of these rules is a
defect, even when every test passes. Names in `code style` are the constants, files and tests where
a rule can be checked.

Words used here:

- **The person** is whoever uses Code Hangar on this PC.
- **An AI app** is an AI tool the person connected to Code Hangar AI Connector, such as Claude Code.
- **Private file** and **Protected Zone** are defined in the sections with those names.
- **A native question** is a Windows message box with No preselected, drawn by the backend and not
  by the app's own window.

Related documents: [`SECURITY.md`](SECURITY.md) (what is supported and how to report a problem),
[`docs/PERMANENT_REMOVAL.md`](docs/PERMANENT_REMOVAL.md) (every way files are deleted),
[`docs/cli-reference.md`](docs/cli-reference.md) and
[`docs/ai-apps-reference.md`](docs/ai-apps-reference.md) (what the command line and AI apps can do).

## Base build

The base build (`core`) must not contain:

- an outbound HTTP client;
- a DNS client;
- a TLS client intended for outbound connections;
- telemetry;
- an updater;
- a remote Git operation;
- a package registry client;
- an external documentation fetcher;
- an agent IPC server;
- a mutation executor.

## Feature flags

`mutation` and `agent_automation` are off by default. The base build must compile and run without
them. `agent_automation` includes `mutation`.

## Local-only policy

The `core` build and Code Hangar without the AI Connector do not read online documentation, fetch
remote repository previews, call GitHub, call package registries, download adapters, send telemetry
or call AI services.

Code Hangar AI Connector has one narrow, opt-in exception, isolated to `agent_automation`:

- AI Assist may call the AI service, or the model server on this PC, that the person configured. See
  "Outbound AI Assist".
- An enabled Second opinion may send the exact evidence the person reviewed to the one AI entry they
  picked for that ask. See "Second opinion".

No model output grants authority to change a file. Remote URLs found on disk are passive metadata.

## Starting the programs

The desktop app, the command-line tool and the connected-app server take the current folder out of
Windows' library search as the first thing `main` does (`SetDllDirectoryW` with an empty string), so
a library file left in the folder they start from is never loaded.

## Questions Windows shows

Every text that can come from a file, a project or an AI app passes one shared filter before a
native question shows it (`crates/hangar-core/src/question_text.rs`):

- control characters, line separators, text-direction marks and invisible characters appear as
  visible codes such as `\u{202E}`, so a name can't hide a line or show itself backwards;
- a name or path over 1,000 characters, and a comment or note over 4,000, is cut in the middle with
  a note saying how many characters are missing;
- a long run of spaces is shown as a count, so text can't be pushed out of view.

Only one native question is open at a time (`NativeQuestionSlot`). A second one is refused or waits;
it never appears on top of the first.

## Data on this PC

### The encrypted list

Code Hangar's list (its SQLite database) is encrypted at rest with SQLCipher.

`openssl-sys` and `openssl-src` are allowed only as transitive dependencies of SQLCipher. The
higher-level `openssl` crate stays forbidden in the base build, and this exception doesn't allow TLS
clients, HTTP clients, outbound calls or package fetching in application code.

The SQLCipher key is wrapped with Windows DPAPI for the current user account (never
`CRYPTPROTECT_LOCAL_MACHINE`) and with a fixed application-specific secondary entropy, so a sweep
that unwraps every `.dpapi` file of the same user can't recover the key without also knowing that
value. A key file written without the entropy is still read and is wrapped again with it. That
re-wrap creates a random new no-follow file, verifies its handle, link count, contents and DPAPI
payload, moves the exact old key by handle to a recovery name without replacing anything, and
promotes the verified new handle. Startup recovers an interrupted promotion before it opens the
list. Predictable stale names, reparse points and hard links never receive key bytes.

While the list is open, the key SQLCipher works out from it can be kept in memory beside it, so a
save doesn't work it out again. It opens only that file and is never written.

Only one opener at a time creates the key, settles an interrupted migration, migrates or sets up the
list: `Db::open` holds an OS file lock on `<database>.open.lock` for all of it, because the desktop
app and the connected-app server open the same list. A second opener waits: the connected-app server
for up to 30 seconds, the desktop for up to 15 minutes, telling the person why. After that it is
refused in plain words. Windows releases the lock of a process that ended. A new key is written to a
temporary name, flushed, and given its final name without ever replacing an existing key file, so
two openers can never end up with different keys for one list, and one opener's migration in
progress is never taken for a crash by another.

A plaintext copy left by migrating an unencrypted database is removed after the encrypted one is
verified. A migration cut short by a crash is settled at the next `Db::open`, before the database is
used: a finished migration's plaintext copy is deleted, a complete encrypted file that hasn't been
promoted is promoted, and otherwise the plaintext is restored so the migration runs again. A crash
can never leave a readable plaintext copy past startup, nor lose data. This is best-effort file
deletion, not a secure wipe.

### Caches and other files

Startup snapshots that contain project names, paths or folder details are index data. They are never
stored in browser `localStorage` or another plaintext cache; when cached, they have the same
per-user protection as the list's key. The folders last used in a folder picker are kept in the
encrypted list for the same reason, not in the window's storage, and only decide where a picker
opens.

Each cache file belongs to the app: reads, writes and clearing use a no-follow, no-recall handle
under the pinned local data folder, require a regular file with one name, and verify identity and
contents. A hard link or a replacement is refused, never truncated through its path.

The app's data folder, and every plaintext file under it, has a protected Windows DACL that gives
full access only to the current user, LocalSystem and local Administrators. The main process applies
and verifies it through no-follow, no-recall handles before opening the list, and fixes existing
single-name files before reading them. A second instance that only hands over a File Explorer
request protects just the root and its inbox, so it never walks a list in use. Edit snapshots,
Viewer drafts and versions, old copies, File Explorer requests and the copies kept for app-list
removal never inherit wider read access. A reparse point, cloud placeholder or hard link is refused
without changing what it points to.

### Start over

"Start over" is authorised by a checksummed manifest written before the data folder is moved. It
records the exact local volume and file identity and, for every file, its type, size, modified time,
single link count and BLAKE3. Startup removes only those exact objects, through no-follow delete
handles, from the bottom up. A corrupt or incomplete manifest, a hard link, a changed file, a new
entry that isn't listed or a replacement with the same name is left in place for the person to look
at.

## Windows shell integration

File associations and File Explorer menu entries are optional, per user (`HKCU`) and reversible.
Code Hangar may register itself as an available handler for `.md`, `.markdown` and `.mdx`, but never
writes or bypasses Windows' `UserChoice`: Windows Default apps stays the person's choice.

Every Code Hangar desktop, installer and uninstaller in the Windows session shares one named mutex
across the ownership check and each registry change. The two editions share one registration owner.
Installing an edition, or changing the setting in it, may deliberately move ownership to that
program; another edition's `OwnerExecutable` is otherwise never overwritten or removed.
Unregistering removes only known values whose exact command, icon and label still match the owning
program, then empty leaves; it never deletes a shell tree recursively, nor an unexpected value or
subkey. The registry has no conditional delete against another program writing at the same time, so
a mismatch is left in place instead of being treated as owned.

Uninstalling the owner hands the registration to the other installed edition when there is one, and
removes the Code Hangar keys otherwise. Uninstalling one edition never deletes the data folder while
the other edition is installed, even when the person ticked deleting the data.

The Code Hangar AI Connector installer adds its install folder to the per-user `PATH` only when
`code-hangar.exe` is there and the change can be bound to an exact ownership receipt. Code Hangar
without the AI Connector never does this.

- No value, `REG_SZ` and `REG_EXPAND_SZ` are distinct states. An install folder containing `;` or
  `%` isn't added: the first would create several entries, the second could resolve to other bytes.
- For an existing value it keeps the registry type and the complete text; for a new one it records
  that there was none and uses `REG_EXPAND_SZ`. Install, upgrade and removal read back text and
  type.
- Removal restores the earlier presence, text and type exactly. After an edit from outside, it
  removes only one unambiguous owned entry and keeps the value's current type.
- An unsupported type, a duplicate owned entry, incomplete metadata or a receipt without both the
  earlier and the owned type is left for the person to repair, never rewritten or guessed. The
  installation still finishes, and says which folder to add unless it runs silently.

An open request from File Explorer or the command line must:

- accept only an existing path on a local drive, never a URL, a protocol, a network share, a mapped
  network drive or a path with `..`. A relative path is resolved against the folder the command ran
  in. A refusal is explained in a Windows notice;
- canonicalise the path and check it again at the API boundary;
- quote the program and the Windows path placeholder independently in every registry command;
- look before registering. A path already inside a registered folder reuses that folder exactly as
  it is: opening never registers, turns on or resumes it, and a paused folder isn't scanned. An
  unknown file opens only in the Viewer. An unknown folder requires an explicit Viewer, Automatic or
  Manual choice; Automatic uses the nearest recognised parent (or the selected folder), and Manual
  accepts only an existing local folder that contains what was opened;
- apply Protected Zone, private-file and indexing exclusions before any preview;
- carry no path in broadcast events. The short-lived request file passed between instances is
  protected with DPAPI for the current user, limited in size and stored under the private
  data-folder DACL. It is created new, promoted, claimed and deleted through the same no-follow,
  no-recall handle of a file with one name, and neither promotion replaces anything. An object with
  the same name, a hard link or a request that fails its check is never moved or deleted;
- start only the read-only scanner, and only for a registered folder that is on.

Shell integration adds no network capability.

Start at sign-in is optional and per user. Its `HKCU\...\Run` value quotes the exact current program
and passes only the fixed `--background` argument. A background start may hide the window, show an
icon near the clock and run bounded read-only refreshes of registered folders. It skips temporary
looks and adds no telemetry, update check, network access or file change.

## The Viewer: files outside the person's projects

The Viewer stays out of the list. Opening, reading, listing, following links in or editing a file in
it creates no scan root, project, node, navigation, Recent, pinned, comment, search, change or
edit-snapshot row, starts no scan and no AI-app matching. Nothing from it appears in Overview,
search, Quick open, duplicates or Recent. An AI app can read or change such a file only through its
own actions, each with a native question (see "Files outside the person's projects").

Every Viewer read checks the requested entry, every folder above it and the local-drive boundary
again, then applies the ordinary bounded preview and the Protected Zone policy to the full path.
Revealing private text is always off there. The first painted frame has its own size limit and needs
no database. A read never waits for indexing, follows a reparse point, downloads an online-only
file, stores a file's text or adds a Recent item. A folder is listed one level at a time on request:
a bounded number of entries, names and metadata only. A strong Protected Zone folder isn't listed. A
local link in a document resolves only inside the folder the person opened (the file's own folder
when a file was opened), never through `..`, an absolute path, a URL, a link or junction, a network
location or an online-only file.

A temporary look at a folder left behind by a closed window or a crash is removed when Code Hangar
starts, before the list is used. Its notes and comments are kept as for a removed project.

Viewer editing, in editions that can change files:

- Editing is off until the person turns it on for that one file, and every change is reviewed before
  it is saved. The Viewer offers no reveal of private files, no comments and no AI features.
- A save is refused unless Code Hangar's list is open and shows the file is outside every registered
  folder. A file in a project is edited only through the project, with the project's previous
  versions.
- A save refuses private and protected paths, with the same classifiers applied to the full path. It
  also refuses a read-only file, a file another program holds without sharing, text containing NUL
  and text above the edit limit, each with a plain reason and nothing changed.
- Text is edited in the file's own encoding: UTF-8 (with or without its mark), UTF-16 with a byte
  order mark, or the PC's ANSI code page (`GetACP`, with no best-fit characters). A file is editable
  only when its bytes decode exactly and encode back to the same bytes. A save whose text holds
  characters that encoding can't write is refused, naming them. Anything else stays read-only.
  Project files are UTF-8 only.
- The save binds one handle that denies other writers and deleters. It proves that the handle's
  volume and file index are the ones inspected before opening, that the file isn't a link, an
  online-only file or a folder, and that its content hash is the one the edit started from. Before
  any other path is used, it holds no-follow, no-recall handles for every folder above the file. An
  old copy's folder is created one level at a time beneath the held private data folder. Replacing
  any folder on the way therefore refuses the save instead of sending a check or a copy somewhere
  else.
- The save is recorded as pending in Code Hangar's `viewer-versions` folder, then the exact previous
  bytes are kept as an old copy, then the file is written in place through the same handle, so hard
  links, alternate data streams (including the download mark), permissions, owner and creation time
  are kept. The written hash is read back and verified before the save is marked done.
- A failed write is undone through the same handle when possible. Otherwise the journal and the
  verified old copy stay, and the Viewer offers to put the old copy back (bound to its hash) when
  the file is next opened, asking first and never deleting a waiting draft. A temporary copy that
  may be left is never deleted unchecked: when it holds exactly the text from before and the file
  doesn't, it joins the old copies.

Old copies, named `<stem>.old<ext>` (for example `notes.old.md`):

- They go to Code Hangar's own `old-copies` folder by default, mirrored by the file's drive and its
  path on that drive, so two files never share a chain. A setting, off by default, puts them next to
  the file, but never in a folder AI tools load by themselves
  (`inplace_write::AI_AUTOLOADED_FOLDERS`, such as `.claude/commands` and `.cursor/rules`), where a
  copy would become a live command or rule.
- A copy is written to a new temporary file, flushed, read back, and given the file's download mark
  and (next to the file) its permissions before it gets its name. An existing old copy first moves
  one deeper (`notes.old.old.md`, and so on). A name with no room for `.old` is refused, and editing
  is off for that file.
- The folder is held open, so neither it nor any folder above it can be renamed, deleted or swapped
  for a link. Every rename goes through a handle of the entry it renames, refuses a link, folder or
  online-only file and never replaces a name. A rotation cut short leaves at most one gap, which the
  next save closes, so nothing is ever overwritten.
- Old-copy names next to the file get the same private and protected checks as the file, and an old
  copy is never edited itself.
- Code Hangar lists, compares and puts back old copies (bound to the hash of the file as shown; the
  replaced text becomes the newest old copy) and opens their folder in File Explorer. It never
  deletes them, and Start over never erases them. Copies an earlier build left next to files are
  still listed.

Drafts:

- While the person types, the text is kept as a draft in Code Hangar's `viewer-drafts` folder,
  encrypted for the signed-in Windows user with DPAPI. It never touches the file and is never kept
  for a private or protected path. A damaged encrypted draft is refused; a plain one left by an
  older Code Hangar is still read.
- A draft is deleted only when a real save of that draft succeeds or the person discards it. Putting
  an old copy back never deletes it, and neither does Start over.

Viewer records are kept per drive:

- The journal and draft key is `drive:<serial>|<path on the drive>` and the old copies live in
  `old-copies\vol-<serial>\`, where `<serial>` is the volume serial number. It is stored on the
  drive itself, so two removable drives that get the same letter never share a chain, a journal or a
  draft, and one drive keeps its records under another letter. The path keeps its exact letter case
  where a folder on the way tells letter case apart.
- A drive whose serial can't be read (or is 0), a mapped network drive, or a drive letter that
  stands for a folder (as `subst` makes) turns editing off and refuses a save or draft before
  anything is written.
- Records an earlier Code Hangar kept by drive letter are still found, listed and usable, marked as
  such, and never migrated by moving. A draft kept that way is copied under the drive only when the
  file on disk is exactly the text it started from; the older draft stays until that copy is saved
  or discarded, or the person chooses "Continue this draft anyway". When the file doesn't match, the
  Viewer says the draft may be another drive's, doesn't bring it back on its own, never writes over
  it and deletes it only when asked. A journal kept that way settles only when the file holds one
  side of its save, never deletes the version kept with it, and its temporary copy always joins the
  old copies.
- Previous versions an older Code Hangar kept in `viewer-versions` are never pruned. They stay
  listed, with a delete action, survive Start over with Keep Recovery and are erased by Start over
  with Erase Recovery too.

## File-change timeline

The timeline is metadata only and bounded. The first completed scan sets a silent baseline. Later
scans may record a path, whether it was created, modified or removed, its node and project, modified
time and size in the encrypted list. It stores no file text and never says which app, session or
person caused a change. An app shown beside an event is context only.

## Cloud-backed folders: nothing is downloaded

OneDrive and other Windows Cloud Files locations are valid project folders, and are never excluded
merely because they are cloud-backed. What matters is whether the contents are on this PC:

- Code Hangar turns on exposed placeholders for its process before any file work, and doesn't rely
  on Windows' older placeholder disguise.
- Listing may look at names, folders, logical size, dates, attributes and placeholder state without
  opening a file.
- Every automatic content read (scan, preview, search indexing, project summary, discovery of
  conversations, background refresh) goes through a no-recall gate. Files that are on the PC may be
  read; online-only files, links, junctions and unknown reparse points are refused.
- Registering a folder, looking inside one, estimating and every scan worker prove the folder, and
  any subtree resumed later, level by level before canonicalising it. A registered folder replaced
  by a link or junction makes the scan fail instead of redirecting it.
- The no-recall handle is checked again before the first byte is read. A file that became
  online-only meanwhile is recorded as such and gives no text.
- Online-only entries stay visible, marked as not downloaded. They give metadata and never text to a
  preview or to search.
- Automatic discovery never walks the user's whole OneDrive, Documents or Desktop. Registered
  folders and folders an AI app or conversation points to inside OneDrive are supported. A search
  the person starts there has strict limits on depth, number of folders and time.
- No scan, search, discovery or background refresh changes a cloud pin or asks for a download, and
  Code Hangar offers no action that does. Downloading is the person's action in File Explorer; Code
  Hangar can read the file on a later pass.
- A cloud-managed file that is on the PC can be read, but that is no permission to move, back up or
  delete it.

## Markdown preview

The Markdown preview must:

- sanitise HTML;
- execute no scripts;
- fetch no remote images;
- open no links on its own;
- hide private files by default, and show their text only after an explicit action by the person;
- keep revealed private text in memory only;
- obey Protected Zones.

A reveal is allowed only for a private file inside a registered local project and outside a strong
Protected Zone. Revealed text is never written to SQLite tables, the search index, persistent
preview caches or logs. Text that contains Code Hangar's own access token for an AI app is never
shown at all, whatever the file is called.

## Private files

A private file is one whose name or place says it holds credentials. Its name, size and dates are
listed. Its text isn't previewed without an explicit reveal, isn't indexed or searchable, and is
never sent to an AI (see "Outbound AI Assist"). The built-in rules
(`hangar_protect::is_sensitive_path`) are:

- anything inside a `.ssh` folder, and a name containing `credential`, `secret` or `token`;
- anything inside the other folders tools keep sign-in keys in: `.aws`, `.gnupg` and `.kube`;
  `.azure` in a user's folder; and in a `.docker` folder only `config.json` (`.docker` and `.azure`
  folders inside a project hold build files, which stay readable). Discovery asks about all five,
  and an AI app may not export into them;
- the sign-in files of AI and developer tools (`.codex/auth.json`, `.gemini/oauth_creds.json`,
  `gh/hosts.yml`, `github-copilot/hosts.json` and `apps.json`), Apple key files (every `*.p8`, so a
  PICO-8 cart too, until the person reveals it), Terraform state (`*.tfstate`, `*.tfstate.backup`),
  `.my.cnf`, `wp-config.php`, `wp-config-local.php`, `wp-config.local.php`, `.yarnrc.yml`,
  `rclone.conf`, `.s3cfg`, `.boto`, `.dockercfg`, `kubeconfig` and `*.kubeconfig`, Maven's
  `.m2/settings.xml`, Wrangler's `.wrangler/config/default.toml` and hub's `.config/hub`, and copies
  of them;
- `auth.json` in any folder, except in a language's folder right below a translations folder
  (`locales/en/auth.json` is a translation file and stays readable; `services/messages/auth.json` is
  private);
- a name containing `password` or `passwd`, unless it ends as a document, as source code in a common
  language or as a web page or style sheet (`password-reset.md`, `ForgotPassword.tsx` and
  `passwords.py` stay readable; `passwords.json`, `.yaml`, `.txt` and other data or settings files
  are private);
- the credential files `.env`, `.envrc`, `.npmrc`, `.pypirc`, `.netrc`, `_netrc`, `.pgpass` and
  `pgpass.conf`, and the OpenSSH private keys `id_rsa`, `id_dsa`, `id_ecdsa`, `id_ed25519` and
  `id_xmss`, under their own name and every name that continues it with a character other than a
  letter or digit: variants (`.env.local`, `.env-dev`, `id_rsa_github`, `id_ed25519_sk`), backups
  (`.npmrc.bak`, `id_rsa.old`) and copies (`.env - Copy`, `.env (1)`, `.env~`, `id_rsa - Copy`);
- env files named for what they configure, `.env` after other text (`production.env`, `docker.env`,
  `app.dev.env`), with the same variants, backups and copies (`docker.env.bak`, `prod.env.old`,
  `api.env.local`);
- a key or certificate store by its extension (`server.pem`, `server.key`, `work.ppk`, `cert.pfx`,
  `.p12`, `.keystore`, `.jks`), and a key named for its use (`deploy_key`, `signing-key`) with its
  backups (`deploy_key.old`, `.bak`), wherever they are;
- a copy of any of these, also read as its original. Windows Explorer names a copy with ` - Copy`
  (in the language Windows speaks) and a browser with ` (1)`, placed before the extension, which for
  a dotfile is its whole name (` - Copy.npmrc`, ` - Copy (2).env`, `docker - Copy.env`). So the name
  is also read without that marker, and is private when either reading is.

Three kinds of name stay ordinary, readable and searchable:

- a template: `example`, `sample`, `template` or `dist` as a whole word anywhere after the
  credential name (`.env.example`, `.env.local.sample`, `.env.example.md`, `.env.example.txt`), or
  as the last word before a named env file's `.env` (`example.env`, `app.sample.env`). Only a whole
  word counts, so `resample.env` and `.env.examples` are private. A private key has no template
  form;
- the public half of a key, `.pub` (`id_ed25519.pub`, `id_rsa - Copy.pub`);
- a document or program about a credential file: a name that ends in prose (`.md`, `.markdown`,
  `.mdx`, `.mdc`, `.rst`, `.adoc`) or source code (`.go`, `.rs`, `.py`) after a word saying what it
  is (`.env-setup.md`, `.env.local.md`, `id_rsa-setup.md`, `id_rsa_test.go`, `deploy_key.md`,
  `api_key.py`), or right after the credential name (`.npmrc.md`, `id_rsa.go`), and the copy Windows
  makes of one (`.npmrc - Copy.md`).

Where a name could be either, it is private:

- a backup with a document extension added is the backup (`.env.bak.md`, `id_rsa.old.md`,
  `.env~.md`);
- an env file with a document extension straight after `.env` is private (`.env.md`,
  `docker.env.md`), because env loaders read `.env.<word>` as the file for the mode `<word>`;
- so is a private key's name followed by prose (`id_rsa.md`, `id_ed25519_sk.md`);
- `.txt` is never a document extension here: Notepad saves `.env` as `.env.txt`, so `.env.txt`,
  `.npmrc.txt` and `id_rsa.txt` are the credential file itself, and only a template
  (`.env.example.txt`) is readable;
- nor is a format a credential file is written in (`.js`, `.json`, `.ts`, `.yaml`, `.sh`, `.ps1`,
  `.php`).

Look-alikes such as `environment.md`, `.envs`, `my.envelope.md`, `.envoy.yaml`, `id_card.md` or
`pgpass.md` stay ordinary files. The AI send gate also refuses any file whose content matches a
secret pattern.

When the rules start hiding a name they used to index, stored text follows without a new scan. The
first open of a list under new rules drops the indexed text of every file they now call private or
protected (its search text, its title, headings and links, and the link evidence drawn from it) and
marks it private, once per rules version (the setting `private_text_rules`). Search and the
project-context list apply the current rules again to every row they read, and the preview
classifies the full path at every open, so older stored text or flags are never trusted. A file with
no indexed text gets its new flags at the project's next scan; until then those read paths, the AI
send gate and the editor already refuse it by name. The pass only ever removes text of files the
current rules hide. When the rules stop hiding a name, the project's next scan reads the file again.

## Protected Zones

A Protected Zone is a folder that holds history or keys rather than project content: `.git`, `.ssh`,
`.aws`, `.gnupg`, `.kube` and the user's `.azure`. Every private file is treated as protected too.
Protected Zones govern preview, reveal, indexing and what may be sent to an AI, and are left out of
recoverable-space figures and cleanup suggestions.

A **strong Protected Zone** can't be revealed, sent or deleted by anyone through Code Hangar. It is
anything inside a `.ssh` folder, and the settings files in which Code Hangar stores an AI app's
access token (`.claude.json`, `.cursor/mcp.json`, `.codex/config.toml` and their copies)
(`hangar_protect::is_strong_protected_path`).

What each kind of cleanup does with private and protected files:

- **Back up and Move to a recovery folder** take the private and protected files of the folder too.
  Before the backup copies anything, the dialog names them and asks for an acknowledgement, and the
  Windows question says how many there are and names the first 20. Each must lie inside the selected
  folder and belong only to that project, and a move takes only what the verified backup covers. One
  that fails any of these blocks the operation.
- **Delete in Review & clean** can remove every file that belongs only to the project. Private
  files, protected files and the Git history each need their own tick for that delete, off by
  default, with a warning. Anything untouched by a tick stays in place and is reported.
- **A move or delete an AI app asks for** never includes private or protected files.

A delete never takes anything in a strong Protected Zone, a file another project uses or a file open
in another program, whatever is ticked. A `.ssh` folder is never even listed.

Links (junctions, symbolic links and other reparse points) are never followed, and what they point
to is never read or changed. No cleanup removes a link.

## Adapters

An adapter describes how one AI app stores its projects. It is declarative data. An adapter may not
run shell commands, JavaScript, Python or PowerShell, make network calls, add or hide logic that
changes files, or delete or back up anything on its own.

## Local graph parsing

The project graph is built on this PC from an explicit list of candidate files, each with a strict
size limit.

- Private files, Protected Zones, reparse points and online-only files are never opened by the graph
  parser.
- Workflow JSON is data. Code Hangar never runs a workflow's nodes, scripts, plugins or shell
  commands.
- Model files are classified by path and extension. For GGUF and safetensors only a bounded header
  may be read; the model's own data isn't read while the graph is built.
- A duplicate-model warning may read only the first 64 KiB, the partial hash already used for
  duplicate candidates. A full model hash is never computed automatically.
- A shared-cache warning is a cautious note based on the shape of the path or on which projects hold
  the file. It never marks space as recoverable by itself.
- Graph links and issues are advice and never grant permission to change a file.

## Local automation and the command line

Local automation is compiled only with `agent_automation`. The `core` build and Code Hangar without
the AI Connector contain no local agent server and don't ship `code-hangar.exe`. In Code Hangar AI
Connector that command-line tool (CLI) is a separate thin program: it links no database, catalog,
file-changing engine, model runtime, MCP server or network client. The running Code Hangar AI
Connector is the only authority on policy and file changes.

The local server must:

- use a Windows named pipe with a protected DACL and remote clients rejected, never TCP, HTTP or
  DNS; claim the first instance before publishing it; prove the user, session and process of client
  and server; use bounded messages and deadlines; and serve at most 16 clients at once, refusing
  more instead of queuing them;
- use protocol `codehangar-agent/2` and answer only the `status` call and the revocation check below
  without a token;
- after writing a response, wait within the same deadline for the exact message
  `codehangar-response-consumed/1`, which the client sends only after it has checked the whole
  response and request ID. A missing or wrong acknowledgement releases that connection and never
  repeats an action;
- publish only a `codehangar/automation-session/1` descriptor without secrets, below the private
  data folder. It is bound to this launch's endpoint, process ID, start time, Windows session, user
  and program file, and held without write or delete sharing while the session lives. A reparse
  point, cloud file, hard link, or a wrong DACL or identity is refused. The CLI proves the live
  server from that descriptor before it reads a token from Windows Credential Manager;
- authenticate every data request. A connected app's token is shown once and only its BLAKE3 hash is
  stored, in the encrypted list. A CLI profile's token is generated in the backend, stored and
  checked under Credential Manager service `code-hangar`, account `automation-cli/v1/<profile>`, and
  never returned to the window, the command line, the environment, stdin or the CLI's output;
- limit every request to explicit scopes and to the app's own projects;
- require `read_body`, or a short permission the person gave for that exact file, before returning a
  file's text;
- keep the private-file and Protected Zone rules above any permission to read. Without a permission
  for that exact file, a file that has other names (hard links) or that a project the app wasn't
  given also holds is refused, and the names are counted before and after the read;
- withdraw a token, raise its authority epoch and withdraw every read permission together, so
  nothing gathered or queued before a revoke survives a recheck;
- record method, app, result and time in the activity log, and never a response or a file's text.

The command surface is fixed and typed:

- `code-hangar help` is the complete list. There are no undocumented aliases, no fallback for a
  missing command and no generic method or JSON escape hatch, except the closed table of app actions
  (`app call`, see "What a connected AI app can do"). `--yes`, `--force`, raw credentials, plans,
  destinations and confirmation tokens are refused. `capabilities.data.cliCommands` lists the
  commands this profile may use now, with the same spelling.
- `cleanup_inspect` reads only. The desktop builds the plan and the risk report and issues a random
  one-use capability that lasts ten minutes, bound to the app and its authority epoch, scopes,
  projects, policy, operation, target identity, scan, plan and risk digests.
- `cleanup_request_review` uses that capability once, after checking all of it again, and creates at
  most one waiting request with its audit record. Repeating the exact `clientRequestId` returns the
  first request; using it for something else is refused. The answer is `awaiting_human` with
  `executed: false`.
- The CLI never approves, resolves or carries out a cleanup. The person chooses the mode, the
  destination and what to do with protected files and links, and completes the desktop's native
  questions and checks.
- Answers from Jev, Codex, the calling tool or any other model are advice. They can't make a file
  eligible, issue a capability, choose a destination, pass a link hold, approve a request or
  authorise a change.
- A stored `final_remove` request from an earlier build stays visible so the person can reject it.
  Approving it deletes nothing.

One call without a credential exists for release acceptance: `CliRevocationVerify` proves that
revoking a CLI profile really withdrew it. It accepts only the exact receipt
`owner-qa:<profile>:<96 random bits>` of one finished test request, and in one transaction proves
that the request was rejected and never carried out, that the profile is off, that its authority
epoch moved on exactly once, that no read permission is live, and that the person's rejection and
the revoke were audited in that order. It answers only fixed yes-or-no values, gives one generic
refusal for every mismatch, records at most one successful check per receipt, and isn't reachable
over MCP. The absence of a Credential Manager entry is a separate check and never proves a revoke.

The Windows identity checks and private DACLs block remote, cross-user, cross-session, stale-process
and endpoint-squatting attacks. They are **not** a sandbox between programs already running as the
same Windows user. A hostile program of the same user may read that user's Credential Manager
entries or do what the account can do. A stolen CLI token is still limited by the live scopes,
projects and policy and can't carry out a cleanup, but Code Hangar doesn't claim containment once
the Windows account is compromised.

Commands, output and exit codes are in [`docs/cli-reference.md`](docs/cli-reference.md).

## Connected AI apps

Connecting an AI app lets it use Code Hangar through the Model Context Protocol (MCP), or through a
paired profile of the command line. The code is compiled only into the `code-hangar-mcp` program,
the `hangar-mcp` and `hangar-appconfig` crates and Code Hangar AI Connector. The `core` build and
Code Hangar without the AI Connector contain none of it, and CI checks their dependency trees for
it.

What an app can call is listed in [`docs/ai-apps-reference.md`](docs/ai-apps-reference.md). This
section says what must hold for all of it.

### The connection

- The server speaks JSON-RPC 2.0 over **stdio only**: one short-lived child process and one peer,
  with no socket, port or listener. stdout carries only JSON-RPC; every diagnostic goes to stderr.
- It requires the app's own token in `CODEHANGAR_MCP_TOKEN` and refuses to run without it. It checks
  the token read-only against an encrypted list that already exists, and never creates, migrates or
  repairs one before that. The list opens only for this Windows user.
- Every call goes through the same dispatcher as the named pipe, with the same authentication,
  scopes, project limits and audit. The MCP adapter opens no other database, runs no queries of its
  own and has no policy of its own.
- The list of tools is computed for each token: an app sees only what its scopes and the person's
  switches allow, and an unknown or withdrawn token sees none. That list is a convenience. Every
  rule is checked again on each call, so an app that shows an old list gains nothing.
- Connecting a supported app with Connect grants every scope, for the projects the person chose. The
  scope picker remains for tools set up by hand. A scope says what an app may ask for, never what
  runs unasked.

Connecting writes to the app's own settings file (`hangar-appconfig`). It backs that file up and
verifies the copy, refuses to overwrite one it can't parse, changes only the `code-hangar` entry
(every other key, the JSON order and the TOML formatting stay), and writes to a temporary file,
flushes it, renames it and verifies the result. Every file involved is limited to 8 MiB before it is
parsed. The target is held without write sharing and its bytes are compared again right before the
change, so an edit made meanwhile is kept and the operation refused. The token is stored there as
plain text, so any program of the same Windows user can read it. Each app has its own token, and
disconnecting removes both the credential in Code Hangar and the entry in the settings file.

### What a connected AI app can do

One closed table (`crates/hangar-api/src/ai_client_surface.rs`) classifies every command of Code
Hangar's window. A test fails when a command is added without a rule.

| Rule | Meaning |
|---|---|
| Free | The app may call it, within its scopes and projects |
| Run | It starts a program: Windows asks the person, for some only the first time |
| Private | It would show a private file: Windows asks the person |
| Authorise | It can't be undone, or deletes Code Hangar's own data: it waits for the person's yes |
| Never | An app can't call it |
| WindowOnly | It only makes sense inside Code Hangar's window |

An app calls one action by name (MCP `call_app_action`, CLI
`code-hangar app call <action> --args <json object>`) and sees what it can use with
`list_app_actions` or `app list`. An action outside the table, one marked Never or WindowOnly, a
wrong or extra argument, a missing scope, or a project, file or folder outside the app's projects is
refused before anything runs.

An app can never:

- change its own permissions: register, pair, revoke or connect apps, give read permissions, answer
  requests, turn Pause, "Let AI apps make changes", "Let AI apps delete permanently" or the comment
  switch on or off, or stop another action;
- set, read, clear or use an AI key, or change which AI is used, its address, its model or where a
  second opinion is sent. It is told to ask the person to change it in Settings. An app that set an
  address of its own would receive whatever the person later asked the AI to explain;
- reset the AI usage counter, change how conversations are shown, or turn a protective setting down:
  it can turn "ask again when a tool updates" on but not off, and can set or lower the usage warning
  but not raise or remove it;
- start over, delete kept notes of removed projects, forget a backup, shrink the data file or answer
  that suggestion.

Acts happen only while Code Hangar is running (its window open, minimised or near the clock). The
desktop writes a "still open" signal every 5 seconds, which counts for 15. An act queued before this
session, or one that has waited over 2 minutes outside the person's own list, is refused. Quitting
refuses the acts still waiting.

### What an app can read

- Lists are filtered to the app's projects. `list_catalog` never tells an app about a project it
  wasn't given.
- A file's text needs the `read_body` scope. Without it, no answer carries text or a hash taken from
  a file: the project summary leaves out the README title and excerpt and the commands read from
  manifests, search matches only paths and names, project checks are offered from manifest names
  alone, version lists hide the hashes, the graph keeps only what a path, a kind and memberships
  give, duplicate groups hide their hashes, and link evidence copied from a file is left out.
- A project inside one of the app's projects that it wasn't given keeps its files to itself. Their
  names and paths show in the outer project's tree, but they can't be previewed, revealed, searched,
  edited or put back, their versions aren't listed, and the outer project can't be summarised whole.
  The deepest project that holds a path decides.
- An app action never reads, edits or gets search text from a file that has other names (hard
  links), because another name may lie outside the app's projects (`refuse_other_names`). When Code
  Hangar can't count a file's names, the app doesn't get it either. A preview
  checks this before and after the read. A direct read (`AgentReadBody`) has the same rule, which
  only a read permission the person gave for that exact file lifts.
- Answers about one project never name another. `node_relationships`, duplicate groups and the
  project graph drop rows of projects the app wasn't given and recount after that; machine-wide
  counts are removed; a conversation that spans projects shows only the app's, without other paths
  or IDs. In a cleanup check, plan or risk report the other projects appear only as "in projects
  this app wasn't given" (`redact_plan_to_grant`, `redact_risk_report_to_grant`,
  `redact_check_links_to_grant`), their links fold into one row that names neither project nor
  file, and the sizes count only the item that was checked.
- An app can read the conversations the person's own list shows, with secrets hidden. Their titles
  need `read_body`.
- An app can list only its own requests (`list_my_requests`).

### Showing a private file to an app

A private file stays hidden from an app until the person says yes in Windows for it. The app asks
with `file_reveal` (scope `read_body`) for one file, or with `allow_private_reads` for a project.
The question names the app, the file or project, and says that the contents, passwords included, go
to that app.

- A yes records only a permission (`ai_private_grant`): one file, once, within 2 minutes; or one
  project, until the window closes, 8 hours at most.
- Permissions end at once when the person closes the window, even if Code Hangar keeps running near
  the clock, and within seconds of quitting. They are all withdrawn when Code Hangar starts and when
  the app is disconnected. The person sees the live ones in Settings and can stop any of them. None
  can be asked for with no window open.
- The contents are read only when the app calls again, and go straight to it. They are never queued,
  stored in a request, audited or searchable.
- A question is asked only when a yes could show something. Pause, or "Let AI apps make changes"
  off, stops new questions.
- Nothing in a strong Protected Zone is ever shown to an app.

### Changes an app can make

A change needs the app's scope, "Let AI apps make changes" on and "Pause all AI changes" off.
Comments need the comment switch instead of "Let AI apps make changes". The desktop carries each one
out under the same lock as those switches, after reading the app's access again and repeating every
check, so a revoke or a withdrawn project that landed meanwhile wins. A call from the MCP server is
queued for the desktop, and the tool waits for the result. While Pause is on, every kind of request
is refused.

No question for what can be undone:

- **Adding a folder, scanning, pinning, making a backup** and settings that aren't the app's own
  permissions.
- **Saving text in a file** of its projects that is shown normally: never a private, protected or
  unreadable one, and only when `expectedContent` still matches the file. The old text is kept first
  as a previous version marked "Before an AI app's change". Putting back an old version
  (`edit_snapshot_restore`), undoing an AI edit session (`undo_ai_edit_session`) and changing one
  recognised value (`apply_value_edit`) follow the same rule.
- **Putting files back** from a recovery folder, only items whose original place is in one of its
  projects.
- **Its own comments.** Author and source come from the authenticated app, never from the call, so
  an app can't write as the person; the name `user` is reserved. An app edits only its own comments,
  and there is no tool that deletes one. It may ask for the person's comment to be changed or
  deleted, which the person decides (`request_comment_change`).

A Windows question every time, naming the app:

- changing start at sign-in or File Explorer entries, listing a service's AI models, looking for AI
  models on this PC, and exporting to a file (which only ever creates a new file);
- deleting Code Hangar's own data: the previous versions of a project (`project_versions_delete`),
  an AI note (`ai_annotation_delete`), or a project's place in the list (`projects_unregister`: its
  files and notes stay, and the question says that its review history goes and every AI app loses
  access);
- choosing the backup or recovery folder for AI requests (`set_ai_request_folder`).

An app can't have Code Hangar look at a program or a network place when it asks for a service's
models: a choice that names a program or folder, and an address starting with `\` or `//`, are
refused before anything is contacted (`provider_models_allowed`).

File work an app asks for is refused as busy while a scan runs, so it never holds the lock behind it
and Pause stays instant. Showing something to the person (`show_*`) brings the window forward, says
which app asked, happens at most once every 5 seconds per app and tells the app only that it was
shown. While the window is hidden, a Windows notice says what an app did, unless the person turned
that off.

### Programs an app can start

- A project check runs only after the person approved that exact check in Windows
  (`project_check_approve`). The question names the app, the project, the check, its command and its
  risks, and says that Code Hangar can't watch or undo what it does. Each run asks again.
- Opening a command-line tool in a project (`open_project_cli`) keeps the question described in
  "Opening a tool in a project's folder". An app may add to a project only a tool Code Hangar knows
  by name.
- Opening a file with its default program (`open_node_external`) asks every time.

These need the `execute_plan` scope. When an app caused the question, it says so instead of "Choose
Yes only if you just asked for this". The lock is held while a question is open or a check runs, so
Pause waits for it.

### Files outside the person's projects

An app may ask to read, list or change a file or folder outside every project, through the Viewer's
rules. Windows asks the person the first time for each file or folder, and again before every save
or put-back. Private and protected files are always refused, and so are the places listed under
"Folders" below, checked both as written and as Windows resolves them.

### The person's own AI

An app may use the person's configured AI (explain, review, suggestions, walkthroughs, notes,
project summaries, second opinion), only on files of its projects that are shown normally, with
`read_body`, "Let AI apps make changes" on and Pause off. The MCP server has no network code, so
these calls go to the desktop, which checks the app's access, scope and projects again before the
send. Each call ends as done or failed and is never run twice. The model is always the person's
choice.

Sending text to an online AI keeps the person's Windows question. When an app caused it, it says so,
says that the answer goes to that app, and marks text the app chose as such. An app never triggers
the first question about using the internet: until the person has allowed it, the app's online
requests are refused.

An app never sends or receives a key. It asks for one to be set up (`request_key_entry`), and the
desktop opens Windows' own credentials window, naming the app and exactly where the key will be
sent. What the person types goes straight into the key store, for the address recorded when the app
asked, and the buffers are wiped. The app learns only that a key was saved.

### Requests: folders, backups, moves and deletes

An app can ask Code Hangar to add a folder, back files up, move them to a recovery folder, delete
them or change the two folders these use (MCP `request_add_folder`, `request_backup_files`,
`request_move_to_recovery`, `request_delete_files`, `request_setting_change`; CLI
`code-hangar ask`). Actions named `mutation_move_start` and `mutation_delete_start` file the same
requests.

Filing changes nothing. It writes one row, after checking that "Let AI apps make changes" is on,
Pause is off, the scopes (`read_structure`; for backups, moves and deletes also `build_plan` and
`execute_plan`) and the app's projects. An app may have 10 requests open. With Pause on, the desktop
asks nothing and leaves requests waiting, including one whose question was open.

Only the running desktop carries a request out. It checks the app's access again, claims the row
once and records the outcome. The MCP server and the CLI never execute anything. Approval and
execution of every cleanup remain in the desktop.

**Folders.** An app never chooses where a copy goes. Backups and moves use the two folders the
person set for AI requests, and with none set the request is refused. Each must be an existing,
plain local folder outside every project, and the two must not contain each other. A folder to add:

- is compared in one spelling worked out from the text alone, without opening the disk. A network,
  device, relative or short 8.3 name is refused;
- must not be a drive, the user's folder or its Desktop, Documents, Downloads or OneDrive, `Users`,
  `Windows`, `Program Files`, `ProgramData` or AppData (a folder inside the user's temporary folder
  is allowed);
- must not be, hold or lie inside a folder already in Code Hangar, Code Hangar's own data, a backup
  or recovery folder, the folder of a removed project whose notes were kept, or a folder of sign-in
  keys.

So adding a folder never gives an app a project the person kept from it, never resumes a paused one
and never exposes a backup. A folder the app adds joins that app's projects and changes no other
permission.

**Backups** need no question: they move and delete nothing.

**Moves, deletes and folder changes.** Moves, deletes and folder changes are never confirmed in the
AI app. Moves and deletes use a Windows question, or wait in the request list if the person chose
that; approving from the list raises the Windows question too. A move backs the files up first. A
delete is asked twice: first a question naming the app, the folder, the way to delete and the number
of files, and then the delete's own question with the exact list. A delete runs Review & clean's own
check with nothing ticked, so private and protected files and folders kept as one item stay, and
only the grant from the delete's own native question with the exact list starts it. Any blocker
refuses the request with its reason.

**Permanent deletes.** An app may ask to delete permanently an item in a recovery folder
(`mutation_final_remove_start`) or a backup (`mutation_delete_backup_start`), when every original
path in it belongs to its projects. By default nothing is deleted or asked: the request waits in one
list, which the person reviews and deletes at once in Settings, through Recovery's own review and
Windows question. One item has one request, and an app may have 200 waiting. If the person put the
item back meanwhile, the request closes as not deleted. The setting "Let AI apps delete permanently"
is off by default, is marked dangerous and takes two warnings and a Windows question to turn on.
With it on, each such request becomes a Windows question at once. After the yes the facts are read
again, and any difference means nothing is deleted.

The app learns the outcome from the tool, which waits up to 90 seconds, or from `list_my_requests`.

**Quick answers.** An app chooses when its questions appear, so one may open while the person is
typing. A yes to a question an app caused counts only when it comes at least 1.5 seconds after the
question appeared. A quicker one is asked again, and three quick ones count as no (`guarded_yes`).
No question is prepared while another Windows question is open.

The shared internal protocol retains the legacy cleanup request enum values so old clients receive a
fixed denial before any parameter or target is looked at, and old waiting rows can still be
reviewed.

### One known coupling

`code-hangar-mcp` links `hangar-api` with `agent_automation`, and through it `hangar-mutation`,
although the MCP tools have no way to reach the code that moves or deletes files. The fixed list of
tools and the shared dispatcher keep it unreachable, and only Code Hangar AI Connector ships that
program. Give the MCP adapter an API dependency without file-changing code before widening what it
can do.

## Changing and deleting files

This section applies to the editions built with `mutation`. Every irreversible action is an explicit
choice, made after a review. [`docs/PERMANENT_REMOVAL.md`](docs/PERMANENT_REMOVAL.md) describes each
way of deleting in full.

### Rules every action follows

- An action works only from a fresh cleanup check (an Operation Plan). It stops if the target's
  `target_fingerprint` changed since the check.
- Links from a part of a paused folder that no scan has read aren't counted in a cleanup check.
- A path on a drive letter must name a direct local volume. The path gate checks `GetDriveTypeW` and
  also `QueryDosDeviceW`, because a `subst` letter looks local while naming a folder under another
  spelling, and refuses folder aliases and mappings it can't read.
- Whether something is gone is decided by one observation with three answers: present with its
  native identity, provably absent below a held local chain of folders, or ambiguous. Network paths,
  WSL, device names, alternate streams, mapped or substituted drives, reparse points, online-only
  files and unreadable objects are ambiguous before they are probed. Ambiguous never means deleted
  or safe to remove. An ordinary difference in letter case is accepted only when volume and file
  identity prove the same object.
- Every action is journaled before it runs, with explicit states for intent, exact identity, archive
  proof (when it has one) and outcome. After a crash, the next start settles what can be proved and
  never resumes an irreversible delete. An outcome that stays ambiguous stays open and blocks
  conflicting actions.
- **An object is never permanently deleted without a verified recovery copy that covers its complete
  supported representation, except through the Review & clean delete modes below, which the person
  chooses explicitly for one reviewed cleanup check.** The backend enforces this, not the window.
  Deleting a backup has its own rules, below.
- Freed space counts completed removals only, never a successful copy. A move to a recovery folder
  on the same drive frees nothing.
- Links are never followed and what they point to is never touched. Backup and move refuse a
  reviewed list that contains a link or a cloud-synced entry; the Review & clean delete modes keep
  each one in place.
- Irreversible grants exist only for one server-built preview digest, one exact count and one kind:
  `PermanentDelete` for Recovery; `DeleteAfterBackup`, `SendToRecycleBin` and `DeleteWithoutBackup`
  for Review & clean. They are random, short-lived and used once. A grant of one kind never
  authorises another.
- No delete, Recycle Bin send or move, by the person or for an AI app, takes a copy Code Hangar is
  keeping (`hangar_mutation::held_copies`). A backup whose folder is outside every project keeps its
  whole folder; one inside, at or around a project keeps the files its list names and the list
  itself. A list that can't be read keeps the whole folder when it is inside a project, and
  everything in it outside the projects when it holds projects. A recovery folder with files in it
  is kept whole. Paths are compared as Windows resolves them. Editing refuses to save into any of
  these.
- Every native question goes through one place (`hangar_api::native_question`). It is owned by the
  main window when that window is visible and answering, and opens on top otherwise. Nothing answers
  it for the person, and a test run refuses it instead of opening it. Tests that link `hangar-api`
  refuse to build with `--release`, where that refusal doesn't exist.

### Moving to a recovery folder

- A move first makes a verified backup that covers the contents of every file it takes.
- The recovery folder must be on the same drive as the files and outside the folder being cleaned
  and every other project. A file goes back only to a folder on the same drive as its recovery
  folder.
- Each file is moved through a handle that holds its identity, after its stamp and BLAKE3 are
  checked against the backup. If the rename succeeds but the file can't be read back, the journal
  records where it is now, so Recovery lists it, and the move reports it as failed.
- Restore all keeps projects whose folders differ only in letter case apart. The backend compares
  the native identity of the folders, and each file still passes its own restore check.

### Deleting permanently from Recovery

- The preview covers a whole project or batch, can't change after it is shown, and lasts 5 minutes.
  Every item needs an `object_archive/2` proof of the exact object, including its allowed streams
  and security metadata, replayed and recaptured successfully. A `backup_manifest/1` backup can't
  authorise this delete.
- The only named stream allowed is one download mark (`Zone.Identifier`, at most 64 KiB) on a file.
  A second mark, a larger one or any other named stream blocks the item before Windows asks for
  permission. A marked file is released only when its final handle holds the mark deny-write and it
  is byte for byte the one in the archive.
- An item Code Hangar can't cover stays in the recovery folder with its reason and never blocks the
  others by itself.
- No global switch governs this. The stored setting that `mutation_final_remove_enabled` reads
  authorises nothing, and the older commands that deleted one entry always refuse.
- The folder where an archive is checked is authorised by identity only: a held directory handle on
  NTFS, on the archive's volume, with the volume serial and file index of the folder first bound.

**The elevated helper.** Windows doesn't know the publisher of these programs, so trust rests on the
maintainer's offline signing key and exact hashes, not on a public Authenticode chain:

- Every release launch (app and helper in both directions, and the guardian) and
  `code-hangar-release-verify` require `code-hangar-release-manifest.json` with a valid RSA-PSS
  signature from the key built in at compile time (`CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX`),
  the canonical program names in that manifest's folder, and the exact SHA-256 of each program. A
  missing, unsigned, forged or edited manifest, a wrong hash, name or place, or a build without the
  key refuses before Windows asks for permission.
- Authenticode is informational. A signature that is absent, self-signed, expired, from an untrusted
  root or that can't be checked for revocation is accepted. One whose digest no longer matches the
  file (`TRUST_E_BAD_DIGEST`), or whose certificate is explicitly distrusted or revoked, is refused.
- What remains: Windows shows no verified publisher, so the publisher name is no trust signal for
  the person. The integrity of the shipped files depends only on the maintainer's offline signing
  key.
- Those hashes don't cover libraries, so the helper loads libraries only from System32. Its first
  act in `main()` is `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)`, and it exits if that
  fails. It is linked with `/DEPENDENTLOADFLAG:0x800` (`crates/hangar-mutation/build.rs`, also used
  for `code-hangar-release-verify`), so its start-up imports are restricted too. A library planted
  beside it is never loaded with administrator rights.

### Deleting from Review & clean

Review & clean offers three ways to delete the files of one reviewed cleanup check: *Back up, then
delete*; *Send to the Recycle Bin*; *Delete permanently, no backup*. Only a person can use them: in
the app, or by saying yes to both native questions that an AI app's delete request raises. A
temporary look, a folder that isn't in the person's projects, can be deleted only with *Back up,
then delete*.

Every mode:

- rebuilds the check and refuses on any change of `target_fingerprint`, scope, link-check or scan
  completeness;
- acts only on files whose volume, identity, size, date and BLAKE3 were read from one no-follow
  handle when the list was made, and checks them again under an exclusive no-follow handle right
  before acting. A file that changed, is open or has more than one name stays and is reported. *Back
  up, then delete* and *Delete permanently, no backup* also keep any file on a drive that isn't
  NTFS, because Recovery couldn't settle an interrupted delete there;
- never includes shared, external-hardlink, link or cloud-synced entries;
- uses a single-use grant bound to that list's digest, the mode and the exact count shown;
- journals the operation and every item before the first side effect, and each item's delete intent
  before its disposition;
- never invokes the elevated helper and never creates a recovery-folder entry;
- lets Stop take effect between items, and removes a folder only when it is empty, never above the
  reviewed target and never through a link;
- reports freed space per drive from completed removals only, and never claims a recovery copy that
  doesn't exist.

**What the person ticks.** Five kinds of file stay unless the person ticks them for this delete. All
five are off by default, and the ticks are part of the check, its backup and any approval about
links (`UnlistedInclude`):

| Tick | What it adds |
|---|---|
| `rebuildable` | Package, build and tool folders (`node_modules`, `target`, `.venv`) |
| `git` | `.git` folders, under a warning that the history can't be rebuilt |
| `caches` | Shared caches other programs use (`.cache`, npm's and pip's caches, the pnpm store, Cargo's registry, uv's cache, Go's module cache, Ollama's models), which those programs download again |
| `private` | The project's own private files |
| `protected` | The project's own settings written by hand that no tool rebuilds (`.cargo/config.toml`, `.cargo/config`) |

- A file's name is judged when the list is made, however old the scan is. The Windows question says
  how many private and protected files go. With *Back up, then delete*, the backup holds a copy of
  the private and protected files ticked.
- A strong Protected Zone (everything in a `.ssh` folder, and the settings files that hold an AI
  app's Code Hangar token) always stays, whatever is ticked.
- A delete an AI app asks for has every tick off.

**Folders kept as one item.** The scan lists a dependency, build or `.git` folder as one item.
Ticked, it is listed when the check is made:

- nothing in it is followed. Each folder inside is checked right before and right after it is listed
  to be the same plain folder. Every file is read and kept or listed by the same rules as any other;
- a ticked folder stays whole when it can't be read completely, holds a folder with its own Git
  history, or holds or lies inside another project in the list. Projects are compared as text and by
  folder identity, and a project folder that can't be read safely counts as inside;
- above 500,000 files, 50 GB or 1,000,000 entries (`unlisted::MAX_LISTED_FILES`, `MAX_LISTED_BYTES`,
  `MAX_WALKED_ENTRIES`), or more files than one delete takes, the check is refused before any file
  is read;
- a file inside a shared cache within a ticked folder stays unless `caches` is ticked too, and a
  `.git` folder there still needs its own tick;
- listing can be stopped, holds nothing and deletes nothing. Nothing found this way is written to
  the list of projects. Any other backup and every move refuse these ticks.

**Links.** Every mode keeps every link (junction, symbolic link or other reparse point) and every
cloud-synced entry of the reviewed list in place instead of refusing the whole list:

- each one is shown by its exact path and journaled as kept; it is never read, followed or deleted,
  and neither is what it points to. A folder that holds a kept entry is never removed;
- where a link points is read from its own data (`FSCTL_GET_REPARSE_POINT` on a handle opened with
  `FILE_FLAG_OPEN_REPARSE_POINT`), through chains of links. Every file at or below a target inside
  the reviewed folder stays;
- a link that points to the reviewed folder or above keeps every file of the list (a **link hold**),
  and so does a link whose target can't be read, because it could be any file;
- confirming and starting read every kept link again and refuse when one now points elsewhere or
  reads differently.

**Passing a link hold** (Code Hangar AI Connector only). A link hold made only of readable links can
be passed by the person's own decision, never by an AI answer:

- the person reviews the warning, ticks "I understand", presses the button and answers yes to a
  native question built from what the backend itself found. That gesture issues one one-use
  approval; no automatic or later check issues or renews one;
- the approval is kept in memory, apart from any AI answer, which the delete never reads
  (`link_hold.rs`, `delete_flow.rs`). It is bound to the target and its fingerprint, the way to
  delete, the ticks, the reviewed folder, every link with its target, and a digest of every file in
  the list with its size and date. Any difference refuses, and nothing is deleted or backed up;
- it lasts 5 minutes and is used once. *Back up, then delete* claims it when its backup starts and
  binds it to that backup; a failed or stopped backup gives it back;
- it lifts only that hold. The links stay, a target inside the folder still keeps what it holds, a
  link that points outside the project must still point to the same place, and every other rule
  above applies. The person then confirms the delete as usual, and Past actions records that a link
  hold was passed.

**The three modes:**

- *Back up, then delete* deletes a file only when the verified `backup_manifest/1` backup named for
  this delete covers it (same source stamp and BLAKE3). The backup copy is held by handle while the
  file is deleted. The backup keeps contents, names, folders and the download mark, not Windows
  permissions, dates or other named streams, so a file with another named stream stays. One Windows
  question covers both steps: the yes holds for 5 minutes, only for the same target, backup and
  exact files, and otherwise the person is asked again before anything is deleted. Code Hangar
  deletes that backup only when you delete it in Recovery (*Delete a backup*, below).
- *Send to the Recycle Bin* isn't a deletion by Code Hangar. It runs as the signed-in user, is
  refused while the process has administrator rights, and cancels any item Windows announces it
  would delete outright. It is offered only on a fixed local NTFS drive whose Recycle Bin is on, for
  items that fit without Windows emptying older ones and whose paths Windows addresses exactly.
  Everything else stays in the project. Before each send every file gets a journaled second name, a
  hard link in a folder of Code Hangar's on the same drive. A file counts as sent only when it has a
  name in the person's own `$Recycle.Bin` that isn't about to be deleted. If Windows deleted
  instead, Code Hangar puts the files back from those names, reports it and stops. A send that can't
  be settled pauses file actions until the person chooses, in Recovery, to put the files back,
  remove the extra names that aren't a file's last one, or keep them as copies. No space is reported
  freed until the Recycle Bin is emptied. This mode is switched on in code (`RECYCLE_MODE_READY`);
  setting it to false hides it and makes its executor refuse before any write.
- *Delete permanently, no backup* creates no copy of any kind. The backend requires the dialog's
  explicit acknowledgement and a shown count equal to the reviewed count. Each file is deleted
  through its exact exclusive handle after a journaled intent, with its link count and delete state
  checked on that handle before it closes.

**After a crash.** An item whose delete intent was never journaled is reported as not reached. The
same identity at the original path means kept; at another path, moved elsewhere; in the person's
`$Recycle.Bin`, sent; with only its safety name, put back. An identity counts as deleted only when
Windows' own not-found answer comes from a lookup proved to be on the recorded NTFS volume and the
original path is gone or names something else. These actions are never resumed, never rolled back
and never reported as undone.

### Deleting a backup

- **Delete a backup (Recovery).** A backup stays until the person deletes it. An AI app may ask for
  it, and the person decides as described in "Requests: folders, backups, moves and deletes".
- A read-only check comes first. It shows the backup's folder, size and number of files and, from
  the journal, how many files deleted by *Back up, then delete*, deleted by *Delete permanently, no
  backup* with a recorded matching BLAKE3, or deleted permanently from a recovery folder have this
  backup as their only verified copy. Another copy counts only when another checked backup lists the
  same path with the same BLAKE3 and that copy, read in full now, still matches; those copies are
  held open until the delete ends. A safety archive doesn't count, because Code Hangar can't put a
  file back from one. When the backup's folder can't be found, every file the journal records
  against it still counts.
- When the backup is the only copy of any deleted file, the dialog says so and the backend refuses
  the delete without the "I understand" acknowledgement.
- The delete uses a fresh one-use permission and runs only when the facts shown still match the
  facts read again at that moment. It is refused while any file in a recovery folder still points at
  the backup, while the backup holds previous versions of edited files, while an action that uses it
  is unfinished, or while its list is missing or unreadable and its folder still exists.
- The backup is marked unusable before the first file is touched. Only the files its manifest
  records are deleted, each only when its path lies strictly inside the backup folder, through one
  no-follow handle checked against the recorded identity and BLAKE3. Nothing else in the folder is
  deleted, and no link is ever followed. A copy that changed, is open or can't be proved stays and
  is reported. The list of files goes last, only when every listed copy is gone. Folders are removed
  only when empty. An interrupted delete is finished by running it again.
- When the list is proved gone from a folder Code Hangar can read, Recovery offers Forget this
  backup. Windows asks first, nothing is deleted, and Code Hangar stops protecting that folder. If
  the backup held the only copy of deleted files, the question says how many and the person must
  tick that they understand. It is never offered for a list that merely can't be read right now, and
  never to an AI app.

### Start over and the data file

- Start over with Erase Recovery too waits while a write is unfinished: a project file whose save
  was cut off, or an AI app's settings file whose change was cut off and doesn't yet read as valid
  and complete. The refusal names the file and offers Keep Recovery, which loses nothing.
- Shrinking the data file never runs while the list is open. The person asks for it, and Code Hangar
  does it at the next start before opening anything. Closing Code Hangar meanwhile leaves the file
  as it was. Code Hangar may suggest it when at least 500 MB and a quarter of the file are unused,
  and never does it on its own.

## Removing a project from AI apps' lists

Removing a project from the AI apps that track it (`crates/hangar-api/src/app_removal.rs`) never
touches the project's own files. It edits only those apps' own lists, and every change is recorded
before it is made, so it can be undone right away or later from Recovery (`removals.json`).

- **A shared settings file never loses what a running app wrote.** Cursor's `storage.json`, Claude's
  `~/.claude.json` and Codex's `config.toml` are opened once without write or delete sharing, must
  be regular files with one name, and are read again and compared through that handle before an
  in-place write, a flush and a read-back. The journal holds the complete earlier contents, hash and
  identity first. An ordinary failure is undone through the held handle. After a crash or power loss
  a Recovery record can put back damaged contents, and keeps someone else's change. Restoring
  follows the same rule.
- **Removing one project never drops another.** An Antigravity file can hold several folders; only
  the target's `projectResources.resources[]` entries are removed, and a restore puts back exactly
  those. In Cursor, Codex and Claude only that project's entry changes, matched by exact path, or by
  proven identity when only the letter case differs. A missing match is refused, and so is an empty
  project path.
- **A whole folder is made private before it moves.** Before a Cursor workspace folder moves into
  Recovery, its complete local tree is listed and pinned by identity, without links or hard links,
  and every path, identity and exact DACL is journaled. A DACL for the current user, SYSTEM and
  Administrators is applied through the held handles and verified before and after the rename. A
  restore moves the private tree back first and then restores every saved DACL, parents first, with
  a read-back. Anything missing, added or replaced keeps the record and refuses. Windows can't take
  back access already given to a handle another program opened earlier; that limit remains.
- **A partial failure is never silent.** Each app is handled on its own. A failure in one is a
  warning, and every change made on disk is saved to `removals.json` before the warning is shown.
- **Restoring overwrites nothing.** Hermes rows are inserted with `INSERT OR IGNORE`, a file or
  folder the app has created again is skipped, and progress is saved so a retry never applies twice.
  A restore writes only under a known settings location, never follows a reparse point and keeps its
  copies inside Code Hangar's own backup folder.

## What changed: evidence only

What changed and Recap are read-only and look back. They combine only evidence already on this PC:
supported AI conversation edit records, the local Git repository, the current project file and
records kept in the encrypted list.

- Git runs directly, without a shell, with `--no-pager`, limited output and an eight-second
  timeout. Each command turns off `core.fsmonitor`, points
  `core.hooksPath` at `/dev/null`, ignores system and global Git settings and removes inherited Git
  variables. Only these can run: `rev-parse --verify HEAD`, `ls-files`, `ls-tree` and `cat-file`,
  each with fixed arguments and full object IDs. Code Hangar compares the versions itself.
- A reviewed Git baseline is a full 40- or 64-character local object ID, passed as one argument and
  never through a shell.
- Comparing a current file refuses reparse points and proves that the target is inside the
  registered project before reading it. Private and protected files, files that aren't UTF-8 and
  files above the read limit are marked unverified and not opened.
- Review records have secrets removed before they are stored, and leave out private paths, Protected
  Zones and paths that can't be proved inside the project. They are stored in the encrypted list
  with limits per entry and per project, and never hold an unredacted conversation. Each has a
  BLAKE3 hash chained to the record before it, read and written in one transaction so two readings
  can't break the chain. If one record fails the check, none of that project's saved reviews are
  shown. Records saved before this check existed are marked and not checked. An older copy of a
  source is left out of the list when newer copies hold every change in it; it stays saved.
- While Code Hangar is open, the What changed screen remembers in memory which tracked files were
  unchanged and what each JSONL conversation file recorded, with secrets already hidden. It uses an
  answer again only while Windows gives the same file, size, write time and change time, and never
  for a file changed in the last two seconds. Mark as reviewed, an edit's question, Explain with AI,
  a summary to share and every answer to an AI app don't use this memory. It is never written to
  disk, and it is cleared when a project is removed and on Start over.
- For Cursor only `edit_file_v2` records with a stored diff are used. Missing line numbers stay
  missing, and prose or unsupported activity never becomes an invented edit.

## Outbound AI Assist

AI Assist and Second opinion are the only code in Code Hangar that connects to anything outside this
PC. They exist only in Code Hangar AI Connector (`hangar-api/online_ai`) and are absent from the
`core` build, from Code Hangar without the AI Connector and from the MCP server. No service is built
in as a default: the person chooses Off, a local model server, an online service or the installed
Codex app.

### What keeps the network code apart

- `reqwest` is declared only in `crates/hangar-ai/Cargo.toml`. `scripts/check-no-outbound-deps.mjs`
  allows that one entry, proves from the `core` dependency tree that neither `reqwest` nor
  `hangar-ai` is in it, and refuses `hangar-ai`, HTTP, DNS and TLS packages anywhere in the tree of
  `code-hangar-mcp`. On Windows `reqwest` uses the system's own TLS (SChannel).
- The two editions have separate window builds: `tauri.conf.json` always runs `build:local`, and
  `tauri.connector.conf.json` runs `build:connector`. `scripts/check-frontend-edition.mjs` fails the
  packaging if Code Hangar without the AI Connector contains the Connector's code, provider
  addresses, AI or MCP commands or texts, or if the Connector lacks them. The check of
  `activeFeatures` while running is a second barrier, not what keeps that code out.

### Which AI is used

- **Off by default.** General AI keeps the details of three options side by side (local model,
  online service, Codex app) and which one is active, in the encrypted settings
  (`general_ai_options_v1`). Only the active one is ever contacted. With Off,
  `resolve_ai_provider_config` fails before a request is built. Changing the active option checks
  its saved details by the same rules as saving them, and changes nothing else. Presets only fill in
  the form.
- **A local model is on this PC.** Its address must be loopback (127.0.0.0/8, `::1` or `localhost`).
  The check parses the address with the same `url` crate `reqwest` uses, so both see the same host,
  including for tricks such as `http://evil.com\@localhost`. It runs when the address is saved and
  again on the exact address of each request. No key is ever sent to a local model.
- **Looking for models is explicit and limited.** Nothing is contacted when Code Hangar starts or a
  page opens. "Find local models" checks only `127.0.0.1` on ports 11434, 1234, 8000 and 8080, one
  after another, for two seconds each, without a proxy. It makes no DNS lookup and scans no network,
  registry or process. What it finds isn't saved until the person chooses it.
- **Redirects are never followed.** Every client uses `redirect::Policy::none()`, so a body or key
  is never sent on to another address.
- **Codex** (`codex` mode) runs a local program the person chose by its full path. That installation
  is trusted: it is started directly, without a shell, in an empty temporary folder, and signs in
  with its own ChatGPT login. Code Hangar never reads or stores its tokens and never replaces it
  with an API key. Changed OpenAI provider settings, unknown setting names, unexpected requests and
  any completed item that isn't the explanation are refused, and configured MCP servers, apps,
  plugins and tools are turned off for that session. One request lasts at most 120 seconds, with 2
  MiB for each message and for the answer, and 16 MiB in all. Stop ends the program; text already
  sent can't be recalled. Technical details shown to the person hide folders, paths, keys and
  private-key text. Refusing unexpected items is an extra barrier, not a claim that Code Hangar
  contains what that program does.

### Keys

- An online service's key is stored only in Windows Credential Manager, through the network-free
  `hangar-credentials` crate. It never reaches the window, the database or a log, and is sent only
  in the service's own authentication header.
- A key is bound to the origin (scheme, host and port) it was saved for. Another path at the same
  origin gets it; another scheme, host or port, and a local model, never do. Saving another address
  neither moves nor clears a key: it is simply not sent there, and Settings says so, until the
  person types that service's key or confirms twice that the saved key is for it. A key from an
  earlier build with no recorded origin is used only when that service was the active option, and
  otherwise waits for the person's confirmation. A key can always be removed.
- Every read, write and delete of a key takes one lock in the process and one named Windows mutex
  shared by Code Hangar's programs in the session. Windows has no conditional delete, and another
  program doesn't honour that mutex, so a credential made outside Code Hangar is never deleted by
  it, and a mismatch is refused.
- A key read for a request stays in a buffer that is wiped as soon as the request ends
  (`vault::Secret`), for explaining, streaming, testing and listing models.
- Tests never touch the real Credential Manager. Every key goes through `hangar_credentials::vault`,
  tests use a store in memory, and every program that links it has a test that fails if the real one
  would be reached.
- **Keys set up outside the window.** A credential saved in Credential Manager under
  `code-hangar-import/jev-typesafe`, `code-hangar-import/jev-openrouter` or
  `code-hangar-import/general-ai` is only reported as found. Use this key checks it by that entry's
  own rules and copies it to that entry; the found credential stays, and the card names it so the
  person can remove it by hand. The credential's fingerprint is checked first, so one that changed
  meanwhile is reported, not used. Replacing a saved key needs a second confirmation. A key for
  General AI is refused while no online service is saved, or if that service changed after it was
  shown. Each use is recorded without the key.

### What is sent

- **Every send passes one gate** (`crates/hangar-api/src/ai_assist.rs`), run again at the moment of
  the send. A private file, or a file whose content matches a secret pattern, is refused as a whole
  before anything leaves this PC. The patterns cover private-key blocks, the token formats of common
  services, connection strings with a password, fixed `Authorization` headers, signed tokens (JWT)
  and a long value assigned to a name shaped like a credential. Names are matched as words, so
  `AZURE_OPENAI_KEY` counts and `monkeyPatch` doesn't. Tests cover both directions.
- **The preview is the request.** Before a send, the person can see the exact address and body,
  built by the same code that sends them after the same checks. The authentication header is never
  shown. For a local model it also shows the possible second request without streaming. Changing the
  target, the kind of answer or the model clears the preview.
- **An online service gets one request.** Streaming is used only with a local model, and only a
  local model that can't stream may get one more request. An answer is limited to 2 MiB, and text
  already received stays if a stream fails.
- Commands that call an AI only read. They never reach the code that plans or changes files. A
  suggested change is held in memory until the person applies it (see "Editing project files").
- Every AI control in the window is shown only when `agent_automation` is active.

### Usage meter

Every call to General AI passes through `hangar-ai::explain`, `hangar-ai::explain_stream` or
`hangar-ai::provider_test`, which count it whether it succeeds or fails. Previews, looking for
models and listing them aren't counted, and neither is a second opinion from Jev.

- The meter keeps only the start time, the number of calls and estimated tokens, in memory. It
  stores no text, path or answer, and closing Code Hangar or pressing Reset clears it. The estimate
  comes from the number of characters and isn't a bill, so Code Hangar shows no price.
- The usage warning is 50,000 tokens by default. Settings offers 10,000 to 250,000, or off. It is a
  warning and never stops a send the person chooses to make, raises an answer's limit, sends
  anything again or skips a check.

### Reading aids

- **Walkthroughs.** The sections, lines and hashes of a file are worked out again from its current
  contents. A file can be up to 2 MiB, and each request stays below 60 KiB. An outdated or invented
  section is refused before a send.
- **Follow-up questions** belong to one file and section, are kept only in memory, and allow three
  turns, one at a time. Each send checks the file, the section and the gate again.
- **The personal glossary** is off by default. The window sends only a term's name; the term, its
  definition and a count are stored, never an answer, code or path.
- **Notes on a passage** stay on this PC. A note needs a passage that appears exactly once in a
  complete, ordinary file. Listing notes checks each against the file again and marks it `current`,
  `moved`, `ambiguous` or `stale`. The passage is never sent by these commands.

## Editing project files

Changing text or a recognised value is a small local correction, not a code editor or a Git client.

- Editing is off when Code Hangar starts and whenever another project is opened. Turning it on takes
  a tick in the dialog and a native question that names the project and its folder. Until it is
  turned off, the project changes or Code Hangar closes, the person's own reviewed saves in that
  project don't ask again. Changes an AI app or an AI suggestion makes aren't covered by it.
- That switch is a barrier for the person, not what authorises a write. The backend checks every
  save on its own: the project and path, the file's current bytes, the hash of the exact text that
  was reviewed, a verified previous version outside the project and an atomic replacement.
- A change is reviewed as a limited comparison made from a fresh read of the whole file. Another
  draft, or a file that changed on disk, is refused. A comparison that was cut says so and never
  weakens these checks.
- JSON and TOML must parse completely. Other supported source files get a simple check of quotes,
  comments and brackets, labelled as not a compiler, and a new structure error is refused. An
  unsupported format gets a clear warning.
- What Code Hangar shows about Git is read only, under the rules of "What changed: evidence only".
  It offers no Git command. Other changed files are counted and never touched.
- Before every write, Code Hangar makes and verifies a previous version outside the project, then
  replaces the file atomically. A file with more than one name is written in place through a
  verified handle, so every name sees the change, and a failed write is undone through that handle
  or left with its previous version. If the number of names can't be read, the save is refused. The
  download mark is kept; a file with another named stream, or marked read-only, is refused before
  anything is recorded.
- Restoring a previous version compares it with the current file first and keeps the current text as
  a version, so it can be undone too.
- Private, protected, revealed, cut, oversized and linked files, files that aren't UTF-8 and files
  outside the project (or only in a temporary look) are refused.
- Deleting a comment or a note asks in Windows first.
- Previous versions have no limit, and a save never deletes one. Past 20 versions of a file, Code
  Hangar suggests cleaning up. Settings deletes only what the person chooses, after a confirmation:
  Code Hangar's own saved copies inside `edit-snapshots` and their records, never a project file, a
  version still being saved or a copy another record uses.

**A suggested change** (Code Hangar AI Connector). The person can ask the AI for a replacement of
one selected passage.

- There is no command that rewrites a whole file or several. The file is at most 60 KiB and passes
  the gate; only the selected passage and the request are sent.
- The passage must appear exactly once in the file.
- The answer is held in memory as a proposal that expires. The window can't supply the path, the
  place or the new text.
- After the person reviews the exact text before and after and confirms, the backend reads the file
  again, compares its hash, finds the passage again and writes it with the rules above. The change
  is recorded as `ai_suggestion`, and undoing the session puts back the text from before its first
  change.

## Project checks

A static check parses the file and looks at its local links without running anything. A project
check runs the project's own code. It is optional, exists only in the editions built with
`mutation`, and is never a terminal.

- Only fixed commands are offered, found from small local manifests: `npm test`, `npm run build`,
  `cargo check`, `cargo test`, `go test ./...` and `python -m pytest`. The window supplies the
  project, the file, the check's name and its fingerprint, and never a program, an argument or shell
  text.
- The person approves each check for each project. The approval is bound to the command, the
  manifest's path and contents, the exact program with its identity and BLAKE3, and the cleaned
  `PATH`. A folder on `PATH` that can't be held is left out, and one that holds the chosen program
  refuses the check. Any change withdraws the approval before anything runs.
- Every run asks Windows again, and says that it runs the project's code outside a sandbox. A
  previous version can restore the checked file, but Code Hangar doesn't claim to undo anything else
  that code does.
- The program starts directly, without a shell, with no input, below-normal priority and a rebuilt
  environment. It is created suspended and joins a Windows Job Object before it runs. The job ends
  with Code Hangar and is limited to 32 processes, 2048 MiB of memory and 120 seconds. At most 64
  KiB of each output is kept, with secrets removed. When the program ends or runs out of time,
  everything it started ends too.
- One check runs at a time. Right before it runs it is detected again, and the file is checked again
  as belonging to that project.
- npm and Cargo get their offline options, which stop package downloads. They can't stop the
  project's own code from using the network, and the question says so.

## Opening a tool in a project's folder

The project page can start a command-line tool the person already has, inside that project's folder,
in its own console window. It exists only in the editions built with `mutation`.

- A tool is one of the few names Code Hangar knows (`CLI_TOOLS` in
  `crates/hangar-api/src/cli_shortcut.rs`) or a bare command name the person typed: letters, digits,
  dot, dash and underscore, at most 32 characters. The window can't supply a program, an argument or
  shell text, and the name must be in that project's saved list.
- The project folder is passed as the working directory and never as text on a command line, so
  nothing in its name can become a command. A folder that is gone or on the network is refused.
- Windows asks the first time a project opens a tool, showing the tool, its program and the folder,
  and again when the program changed (its path, identity, size or date). The person can turn off
  asking again after an update; a different program path always asks. After the yes the backend
  checks the choice and the folder's identity again before anything starts. A no opens nothing.
- The console is the `cmd.exe` in the Windows system folder that `GetSystemDirectoryW` returns,
  started with `/D /V:OFF /S /K`, `CREATE_NEW_CONSOLE` and `NoDefaultCurrentDirectoryInExePath=1`.
  Finding the tool, and the console's own `PATH`, leave out relative, network, substituted, linked
  and project folders, so a program inside the project can't pass for an installed tool.
- The tool runs as the person, never with administrator rights. Code Hangar captures, reads, logs
  and waits for nothing, and says that what the tool does, including on the internet, is up to the
  tool.
- Each project has its own list of tools. Adding or removing one installs and changes nothing about
  the tool itself. Finding a tool is advice and never decides whether it may start.

## Second opinion

A second opinion is advice from an AI about a removal the person is considering. It is off until the
person chooses an AI for it, and it can never make anything happen.

### Two separate AI entries

- Code Hangar AI Connector has two AI entries, Jev and General AI. Explain with AI uses only General
  AI. A second opinion uses the entry the person picks for that ask; a default can be saved.
- A Jev key is never used by General AI and a General AI key never by Jev, even when both use
  OpenRouter. So an OpenRouter key saved for Jev is only ever used for Jev. General AI reads only
  its own key slots (`ai-provider-api-key` and the older `anthropic-api-key`) and Jev only its three
  (`jev-decision-api-key`, `jev-openrouter-decision-api-key`, `jev-compatible-decision-api-key`).
  Every read goes through one function, and a test proves that neither can read the other's key.
- Agreeing to one never covers the other. Every send needs its own exact preview and its own press
  of Send. Saving settings sends nothing.
- Saving checks the settings and a typed key together, and writes the key last, so a refused save
  never replaces a saved key.
- Settings saved before the two entries existed still load: `jev` becomes Jev at TypeSafe,
  `jev_compatible` becomes Jev at another address (even one on openrouter.ai), and `explain_ai`
  becomes General AI. An unknown value loads as off, and settings that can't be read send nothing.

### Jev

- Jev runs at TypeSafe (always `https://api.typesafe.ai/v1/systemone`), at OpenRouter (always
  `https://openrouter.ai/api/alpha/decisions`) or at another address the person typed, each with its
  own key. No redirect, automatic fallback or other endpoint receives a Jev key.
- Code Hangar asks TypeSafe for `jev-latest` and OpenRouter for `~typesafe/jev-latest`, so a new Jev
  (1.14 and later) keeps working without a new Code Hangar. TypeSafe must answer with a Jev revision
  (`jev-` and dot-separated numbers, optionally with a dated build, such as `jev-1.13.0`), and
  OpenRouter with a Jev revision, with or without `typesafe/`, or that exact alias. Any other model
  name is ignored. The revision is shown with the answer, and the answer's shape, choice,
  probability and confidence checks apply unchanged to every revision.
- An answer is labelled Jev only when it came from TypeSafe or OpenRouter. One from another address
  names its host and the model it returned.
- Another address must use https, or http only on this PC, without a user name, query, fragment or
  backslash. It is parsed with the `url` crate and checked again after every rewrite. Its optional
  key is sent only to the exact origin it was saved for. A model name is at most 128 characters
  without spaces or control characters, and an answer that names another model is ignored.
- When a service refuses a request, at most 200 characters of its message are shown, without control
  characters, markup or anything shaped like a key. Requests to OpenRouter carry no Referer or
  X-Title header.

### General AI

General AI answers through the same code, checks and key as Explain with AI. It is asked for strict
JSON, `{"choice","reason"}`. Anything that can't be read, has extra or repeated keys, repeats the
placeholder text or gives a choice other than `yes`, `no` or `needs_user_review` is an error, never
a yes. If its settings change while it answers, the answer is dropped.

### Sending and stopping

- The preview shows the source, the address and the exact body, and the approval is bound to them.
  The gate described in "What is sent" runs first. Each send is recorded under `decision_provider`.
  For Codex the preview is the text sent, and it says that Codex also exchanges messages of its own.
- What the evidence describes is read again before the send and after the answer. A changed plan,
  evidence or setting drops the answer. An answer expires after 5 minutes.
- Stop is checked right before anything is sent. A stop before then sends nothing and is recorded as
  `stopped_before_sending`; a later one is recorded as `cancelled` and its answer is ignored,
  because a sent request can't be recalled. For Codex each request has its own stop flag, so
  stopping one never ends another, and nothing about the files is sent if the stop comes before the
  last step (`turn/start`).
- No model is bundled, downloaded or run by Code Hangar. "Model" is only the name sent in the
  request.

### What an answer can't do

The answer never selects a delete mode, ticks an acknowledgement, enables a button, passes a link
hold or replaces a confirmation. It can't make a file eligible, issue a permission or approve a
request, and a score is not a probability that deleting is safe. The person can independently review
a link warning and make that local choice without any model answer, then confirms the action as
usual.

### What the evidence contains

A second opinion can be asked in six places, a closed list the backend picks from: a cleanup check,
Delete in Review & clean, Delete there when a link hold keeps every file, Move, Delete permanently
in Recovery, and removing a project from AI apps' lists. Each asks a fixed question, and an approval
for one place or one way to delete never sends for another.

The backend builds the evidence. It never contains a file's contents, an absolute path, a registry
path or text from a conversation, and never names another project or its files: a link from one
reads "a file in another project" (`review_evidence.rs`). It says what was checked, what wasn't and
what blocks the removal. File and folder names in it are marked as untrusted.

- **A cleanup check, Delete and Move.** The facts are fixed words, counts, sizes and dates, the
  files that link to the target, whether `.gitignore` lists it, and which manifests and lockfiles
  could rebuild it. Code Hangar also reads the project's text files on this PC, without following
  links and skipping private and protected ones, to say which of them mention the target's files by
  name (`deletion_facts.rs`: at most 3,000 files, 512 KiB each and 40 MiB in all), and says whether
  an identical copy exists elsewhere in the project and whether the project's build writes it. Only
  names and counts are sent.
- **Delete with a link hold.** This evidence holds no file, folder or link name at all, so a name in
  the project can't steer the answer. It describes the links by number and level, what deleting past
  them would do, whether the folder's package tool has a manifest and a lockfile to rebuild it, how
  many files link into it, and what the delete would take and keep, counted from the delete's own
  list. A link that can't be read refuses the question. Anything the check couldn't verify is stated
  as a limit. No file is opened, so the evidence says that the delete may take fewer files than
  counted.
- **Link counts** come from Code Hangar's own index, which reads the project's docs (up to 1 MB
  each) and its workflow files as the last scan found them. The evidence always says so and never
  calls the count complete. A name that couldn't be checked is reported as unknown, never as absent.
- **Recovery.** The evidence only reads the stored preview (`final_remove_facts.rs`) and refuses one
  that is missing, used, over 5 minutes old or for another project.
- **AI apps' lists.** Only fixed app names, counts and yes-or-no facts are sent, never the project's
  name or folder.

The first time the person reaches a removal with no second opinion set up, a card offers one. It
sends nothing and never changes, blocks or allows the removal. "Not now" isn't asked again until the
person turns the offer back on in Settings.
