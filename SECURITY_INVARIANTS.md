# Security Invariants

These invariants are mandatory for Code Hangar.

## Base build

The base build must not contain:

- outbound HTTP client;
- DNS client;
- TLS client intended for outbound connections;
- telemetry;
- updater;
- remote Git operation;
- package registry client;
- external documentation fetcher;
- agent IPC server;
- mutation executor.

## Feature flags

`mutation` must be off by default.

`agent_automation` must be off by default.

Base build must compile and run without these features.

## Local-only policy

The strict `core` lane and Code Hangar without the AI Connector do not read online documentation, fetch remote repository previews, call GitHub APIs, call package registries, download adapters, upload telemetry or call provider APIs.

The connector edition has one narrow, opt-in exception: AI Assist may call the provider or loopback model server the user configures. Separately, an explicitly enabled Second opinion may send the exact user-reviewed evidence to the one AI entry the person picked for that ask: Jev, at the fixed TypeSafe HTTPS endpoint, at the fixed OpenRouter HTTPS endpoint or at a user-chosen https address or loopback http address (each with its own key, sent only to that destination; at another address the key is optional), or General AI, the AI configured for Explain with AI (that provider's own settings and key). No model output grants mutation authority. That exception is isolated to `agent_automation` and documented under "Outbound AI Assist" below.

Remote URLs found on disk are passive metadata.

## Database at rest

File-backed SQLite databases are encrypted at rest with SQLCipher.

`openssl-sys` and `openssl-src` are allowed only as transitive build/runtime dependencies of SQLCipher for local at-rest database encryption. The higher-level `openssl` crate remains forbidden in the base build, and this exception does not permit TLS clients, HTTP clients, outbound network calls or package fetching in application code.

The SQLCipher key is wrapped with Windows DPAPI bound to the current user account (never `CRYPTPROTECT_LOCAL_MACHINE`) and additionally with a fixed application-specific secondary entropy, so a generic same-user "unwrap every `.dpapi` blob" sweep cannot recover the key without also knowing the app's entropy value. Legacy key blobs written without entropy are still accepted on read and transparently re-wrapped with entropy. The re-wrap creates a random new no-follow file, verifies its handle, link count, readback and DPAPI payload, moves the exact old key by handle to a no-replace recovery name, and promotes the verified new handle. Startup recovers an interrupted promotion before opening the catalog. Predictable stale names, reparse points and hardlinks never receive key bytes.

Only one opener at a time creates the key, reconciles an interrupted migration, migrates or initialises a catalog: `Db::open` holds an OS file lock on `<database>.open.lock` next to the database for all of it (the desktop app and the connected-app server both open the same catalog). A second opener waits, and after 30 seconds is refused in plain words; a lock left by a process that ended is released by Windows. The key file is created only with `create_new`, and an opener that finds one already there reads and uses it, so two openers can never end up with different keys for one catalog, and one opener's in-flight migration is never taken for a crash by another.

Plaintext database migration artifacts must be removed after a successful encrypted migration. A migration interrupted by a crash is reconciled at the next `Db::open` *before* the database is used: a completed-but-uncleaned plaintext copy is deleted, a complete-but-unpromoted encrypted temp is promoted, and otherwise the plaintext is restored so migration re-runs — so a crash can never leave a readable plaintext copy of the database on disk past startup, nor lose data. This is best-effort file deletion, not a secure wipe guarantee.

Startup snapshots that contain project names, paths or scan-root metadata are treated as index data. They must not be stored in browser `localStorage` or other plaintext UI caches; if cached for startup responsiveness, they must be protected with the same local-user boundary as the encrypted inventory key. Each cache leaf is app-owned: reads, writes and clearing use a no-follow/no-recall handle under the pinned local data folder, require a regular single-link file, and verify identity and readback. A hardlink or replacement is refused and never truncated through its pathname.

The desktop app-data root and every app-owned plaintext descendant use a protected Windows DACL granting full access only to the current user, LocalSystem and local Administrators. The primary process applies and verifies that DACL through no-follow/no-recall handles before opening the catalog, and migrates existing direct, single-link descendants before reading them. A secondary shell handoff protects only the root and inbox so it never traverses an in-use catalog. Edit snapshots, Viewer drafts/versions, old copies, shell requests and app-removal recovery pre-images must never inherit profile-wide or sandbox-group read access. A reparse point, cloud placeholder or hardlink fails closed without changing its target.

"Start over" cleanup is authorized by a checksummed versioned manifest written before the data directory is moved. The manifest records the exact local volume/FileId and, for every file, its type, size, modified time, single-link count and BLAKE3. Startup removes only those exact objects through no-follow delete handles, bottom-up; a legacy/corrupt proof, hardlink, modified file, new unlisted entry or same-name replacement is left in place for manual review.

## Windows shell integration

File associations and File Explorer menu entries are optional, per-user (`HKCU`) and reversible. Code Hangar may register itself as an available handler for `.md`, `.markdown` and `.mdx`, but must never write or bypass Windows `UserChoice`; Windows Default Apps remains the user's authoritative choice.

Every Code Hangar desktop, installer and uninstaller in the Windows session shares one named mutex across the ownership check and each registry mutation. A different edition's `OwnerExecutable` is never overwritten or removed. Unregistration removes only known values whose exact command/icon/label still matches the owning executable, then removes empty leaves; it never recursively deletes a shell tree or an unexpected value/subkey. Registry has no conditional delete against an arbitrary non-cooperating same-user writer, so a mismatch is preserved instead of being treated as owned.

The Code Hangar AI Connector installer adds its install directory to the per-user `PATH` only
when `code-hangar.exe` is present and it can bind the change to an exact
ownership receipt. Absence, `REG_SZ` and `REG_EXPAND_SZ` are distinct states.
An install directory containing `;` or `%` is not registered: the first would
create multiple components, while the second could resolve to different bytes
when the value is `REG_EXPAND_SZ`.
For an existing value it preserves the registry type as well as the complete
text; for a newly created value it records absence and uses `REG_EXPAND_SZ`.
Install, upgrade and removal read back both text and type. Exact removal restores
the prior presence, text and type; after an outside edit it removes only one
unambiguous owned component while preserving the current value's type and
presence. Unsupported types, duplicate owned components, incomplete metadata
and legacy receipts without both prior and owned types are preserved for manual
repair rather than rewritten or guessed. Code Hangar without the AI Connector never performs this
`PATH` integration.

Incoming shell-open requests must:

- accept only existing absolute paths on local drives, never URLs, protocols, UNC shares or mapped network drives;
- canonicalise and revalidate the path at the API boundary;
- quote the executable and Windows path placeholder independently in every registry command;
- inspect before registering: a path already contained by a registered root reuses that root exactly as it is — opening never re-registers, re-enables or un-pauses it, and a paused root is not scanned; an unknown file opens only in the Viewer, while an unknown folder requires an explicit Viewer, Automatic or Manual choice;
- keep the Viewer out of the catalog: opening, reading, listing, following links in or editing a file in the Viewer creates no scan root (ad-hoc or registered), project, node, nav, Recent, pinned, comment, search-index, change-evidence or edit-snapshot row, starts no scan and no AI-app/session correlation, and nothing from it appears in Overview, search, Quick Open, duplicates, Recent or to connected AI apps; Automatic uses the nearest recognised ancestor (falling back to the selected folder or file parent), and Manual accepts only an existing local folder that contains the opened target;
- preserve Protected Zone, sensitive-file and indexing exclusions before preview;
- carry no path in broadcast events; the short-lived cross-instance request envelope is DPAPI-protected for the current Windows user, size-bounded and stored under the private app-data DACL. CREATE_NEW writing, promotion, claiming and deletion stay on the same no-follow/no-recall single-link handle; both promotions are no-replace. A same-name, hardlinked or unauthenticated object is never moved or deleted;
- start only the existing read-only scanner, and only for a registered, enabled root; project modes may refresh local AI-app/session correlation, while the Viewer never does. Shell integration creates no network capability, and its only file-changing path is Viewer editing, below.

Direct shell preview and every Viewer read must revalidate the original requested
entry, every ancestor and the local-drive boundary, then reuse the ordinary bounded
preview and Protected Zone policy applied to the full path, with sensitive reveal and
relaxed preview always off. The first painted frame is capped independently of the
normal preview and its full bounded expansion remains DB-independent. It must not
wait for indexing, follow a reparse point, hydrate a cloud placeholder, persist a file
body or add a Recent item. A Viewer folder is listed one level at a time on request
(a bounded number of entries, names and metadata only, no recursion and no body
reads); a strong Protected Zone folder is not listed. A local link in a Viewer
document resolves only inside the folder the person opened (the file's own folder
when a file was opened), never through `..` above it, an absolute or drive path, a
URL, a link or junction, a network location or an online-only placeholder. Ad-hoc
roots left by earlier versions, and temporary looks left by a window close, exit or
crash, are removed when Code Hangar starts, before the catalog is used; their notes
and comments are kept as for a removed project.

Viewer editing (files outside your projects), in editions with local file actions:

- Editing is off until the person turns it on for that one file, and every change is
  reviewed before it is saved. The Viewer offers no reveal of private files, no
  comments and no AI features.
- A save is refused unless Code Hangar's list is open and shows the file is outside
  every registered root. Files in a project are edited only through the project,
  with its own previous versions.
- A save revalidates the path as above and refuses sensitive, protected and strong
  Protected Zone paths with the same classifiers applied to the full path. It also
  refuses a file marked read-only, a file another app holds without sharing, text
  containing NUL and text above the edit limit, each with a plain reason and
  nothing changed. Text is edited in the file's own encoding: UTF-8 (with or
  without its mark), UTF-16 with a byte order mark, or the PC's own ANSI code page
  (GetACP, decoded and encoded by MultiByteToWideChar / WideCharToMultiByte with
  no best-fit characters). A file is editable only when its bytes decode exactly
  and encode back to the very same bytes; a save whose new text holds characters
  that encoding can't write is refused, naming them. Anything else (damaged
  UTF-8, a broken UTF-16 character, bytes the code page doesn't read) stays
  read-only. Project files stay UTF-8 only.
- It binds one handle that denies other writers and deleters. It proves that the
  handle's volume and file index equal the identity inspected before opening and
  that the file is not a link, an online-only file or a folder. It compares the
  file's content hash with the hash the edit started from; a mismatch refuses the
  save. Before the journal key, AI-loaded-folder check, old-copy mirror or any
  other pathname operation is evaluated, the Viewer retains no-follow/no-recall
  handles for the complete target-parent chain. An app-owned old-copy destination
  is created one component at a time beneath the separately retained private
  app-data chain. Replacing any ancestor therefore refuses the save instead of
  redirecting a check or copy to another local tree or a network target.
- While the person types, the text is kept as a draft (soft save) in Code
  Hangar's own `viewer-drafts` folder, keyed by a hash of the file's drive and
  its normalised path on that drive (see "Viewer records are kept per drive"
  below) and checked against the key it was made for (with its exact letter
  case when a folder on the way tells letter case apart). A draft never touches the file,
  is never kept for a private or protected path, and is deleted only once a
  real save of that draft succeeds or when the person discards it: a put back
  never deletes it, and Start over (even Erase Recovery too) never erases it. On
  Windows a draft is kept encrypted for the signed-in Windows user (DPAPI, the
  same helper as the project-list cache); a plain draft left by an older Code
  Hangar is still read, and a damaged encrypted one is refused. Changes already
  kept as a draft don't make closing Code Hangar or leaving the Viewer ask to
  discard them; changes typed since the last draft still do.
- Before a real save writes, it records the save as pending (journal) in Code
  Hangar's own `viewer-versions` folder, then keeps the exact previous bytes as
  an old copy `<stem>.old<ext>` (`notas.old.md`). By default the copy is never
  written inside the person's folders: it goes to Code Hangar's own
  `old-copies` folder, mirrored by the file's drive and its path on that drive
  (`vol-<serial>\` then every folder, in the extended-length form past 260
  characters; a file under a case-sensitive folder gets its own `exact-<hash>`
  branch first), so two files never share a chain, not even on two drives
  Windows gave the same letter. Only the Settings switch "Keep the
  old copy next to the file" (off by default) puts it next to the file, and
  never for a file in a folder AI tools load by themselves
  (`inplace_write::AI_AUTOLOADED_FOLDERS`: `.claude/commands`, `.cursor/rules`
  and similar), where a copy would become a live command or rule; that save
  says why. Copies an earlier build left next to files stay there and are still
  listed. The copy is written to a new temporary file in the chain's folder,
  flushed and read back, given the file's download mark and (next to the file)
  its permissions, then given its name. An existing old copy first moves one
  deeper (`notas.old.old.md`, and so on, with no limit other than the longest
  name Windows allows; a name with no room for `.old` is refused, and editing is
  off for it). The chain's folder is held open so it (and every folder above
  it) can't be renamed, deleted or swapped for a link, and ancestors are proved
  again once it is held. Every rename goes through a handle of the entry it
  renames, relative to that held folder handle, refuses a link, folder or
  online-only file and never replaces an existing name; a rotation cut short
  leaves at most one gap, which the next save closes, so nothing is ever
  overwritten. The folder is flushed before the file is written. Old-copy names
  next to the file get the same private/protected checks as the file, and an
  old copy (next to its file or in Code Hangar's folder) is never edited itself.
  The save then
  writes in place through the same handle, so hard links, alternate data streams
  (including the download mark), permissions, owner and creation time are kept.
  It re-reads and verifies the written hash before it marks the save done.
- A failed write is undone through the same handle when possible. Otherwise the
  journal and the verified old copy stay, and the Viewer offers to put the old
  copy back (bound to its hash) when the file is next opened, asking first and
  never deleting a waiting draft. A journal whose file already holds one side
  of its save is settled. A temporary copy it may have left is never deleted
  unchecked: when it holds exactly the text from before and the file doesn't,
  it joins the chain as the newest old copy; otherwise it is removed. A
  journal kept under the drive letter (an earlier layout, below) is the
  exception: settled on its own, it never deletes the version kept with it and
  never removes its temporary copy, which always joins the chain.
- Old copies hold the person's text: Code Hangar lists them, compares them and
  puts them back (Undo, Put back, bound to the hash of the file as shown; the
  replaced text becomes the newest old copy), opens their folder in File
  Explorer (the folder is worked out from the file's path in the backend), but
  never deletes them, and Start over never erases them.
- Viewer records are kept per drive. The journal and draft
  key is `drive:<serial>|<path on the drive>` and the old-copies mirror is
  `old-copies\vol-<serial>\…`, where `<serial>` is the volume serial number
  (`GetVolumePathNameW` + `GetVolumeInformationW`, eight hex digits). It is
  stored on the drive itself, so two removable drives that get the same letter
  never share an old-copies chain, a journal or a draft, and one drive keeps
  its records under another letter; a volume GUID was not used because
  Windows makes it up per PC. A drive whose serial can't be read (or is 0), a
  mapped network drive, or a drive letter that stands for a folder
  (`QueryDosDeviceW` answers `\??\…`, as `subst` makes; the same file would
  also be reached by its real path under another key) or whose meaning can't
  be read, fails closed: editing is off and a save or draft is
  refused before anything is written. Records an earlier Code Hangar kept by
  drive letter (`old-copies\E\…`, a key that is the full path) are still found,
  listed and usable, marked as from before Code Hangar told drives apart; they
  are never migrated by moving. When the file on disk is exactly the text a
  draft kept that way started from, it is only copied under the drive
  (read-back check; the copy names the draft it came from) and the older draft
  stays, since another drive that used the same letter may hold an identical
  file; the older one is removed only when that copy is saved into the file or
  discarded (and the older one is still exactly as copied), or when the person
  chooses "Continue this draft anyway" (copy, read-back check, then removal);
  a draft already kept under the drive is
  never replaced. When the file doesn't match, the Viewer says the draft may be
  another drive's, doesn't bring it back on its own, never writes over it (new
  typing is kept as the file's own draft beside it) and deletes it only when
  asked. A journal kept that way settles only when the file holds one side of
  its save, blocks other saves as before, and its put back is bound to the old
  copy's recorded hash; a journal kept under a drive settles only against a
  file on that drive.
- Previous versions that an older Code Hangar kept in
  `viewer-versions` are never pruned, stay listed in the Viewer and in Settings
  with a delete action, survive Start over › Keep Recovery and are erased by
  Start over › Erase Recovery too.

Start-at-login is optional and per-user. Its `HKCU\...\Run` value must quote the
exact current executable and pass only the fixed `--background` argument. A
background launch may hide the window, create a local tray menu and start only
bounded read-only refreshes of registered roots. It must skip temporary looks
(ad-hoc roots) and must not add telemetry, update checks, network access or mutation.

The local file-change timeline is metadata-only and bounded. The first completed
scan establishes a silent baseline; later completed scans may record path,
created/modified/removed kind, node/project identity, mtime and size in the
encrypted catalog. It must not store file bodies or assert causal attribution to
an application, session or agent. App correlation displayed beside an event is
context only.

## Cloud-backed roots and zero implicit hydration

OneDrive and other Windows Cloud Files locations are valid project roots. They
must not be excluded merely because they are cloud-backed. The safety boundary is
content locality:

- Code Hangar enables exposed-placeholder compatibility for its process before
  filesystem work. It must not rely on Windows' legacy placeholder disguise.
- Enumeration may inspect names, directories, logical size, timestamps,
  attributes and placeholder state without opening file bodies.
- Every automatic content read (scanner, preview, search indexing, project
  summary, discovery transcript/database reader and resident refresh) must use a
  no-recall gate. Materialized Cloud Files may be read; online-only placeholders,
  ordinary links, junctions and unknown reparse points must fail closed.
- Registration, ad-hoc investigation, estimate and every scan worker must prove
  the scan root and any resumed subtree component-by-component before
  canonicalisation. Replacing a registered root/subtree with a link or junction
  must fail the scan rather than redirect it.
- The no-recall handle must be rechecked before the first byte read. A state race
  updates the stored identity to Cloud-only and yields no body.
- Online-only entries remain visible as `Cloud-only · content not indexed`; they
  contribute metadata but never FTS or preview body text.
- Global automatic discovery must not traverse the user's broad OneDrive root,
  Documents or Desktop. Registered roots and app/session-linked paths inside
  OneDrive remain supported. Explicit exploratory cloud discovery must have
  strict depth, directory-count and wall-clock budgets.
- A scan, global search, discovery pass or resident refresh must never change a
  provider pin or request hydration. The base build offers no hydration action,
  because initiating a OneDrive download would violate its no-outbound-network
  dependency boundary. Materialization remains an explicit Windows Explorer/user
  action; Code Hangar can read the file on a later pass once it is local.
- Reparse/cloud identity remains conservative for mutation even when content is
  materialized. Being locally readable is not permission to move, back up or
  delete a provider-managed placeholder.

Code Hangar and Code Hangar AI Connector share one registration owner. Installing or changing settings in one edition may deliberately transfer ownership to that executable; uninstalling the owner rebinds to the other installed edition when present, otherwise it removes the dedicated Code Hangar keys.

## Markdown preview

Markdown preview must:

- sanitise HTML;
- execute no scripts;
- fetch no remote images;
- auto-open no links;
- block sensitive files by default;
- reveal sensitive text only after an explicit local user action;
- keep revealed sensitive content transient in memory only;
- obey Protected Zones.

Explicit reveal is allowed only for sensitive files that are already inside a registered local project and are not inside a strong Protected Zone. Revealed content must never be written to SQLite tables, FTS, persistent preview caches or logs.

## Private files

A private (sensitive) file is one whose name or place says it holds credentials. Its
name, size and dates are listed; its text is not previewed without an explicit reveal,
not indexed, not searchable and never sent (see Outbound AI Assist). The built-in rules
(`hangar_protect::is_sensitive_path`) are:

- anything inside a `.ssh` folder, and a name containing `credential`, `secret` or
  `token`;
- anything inside the other folders tools keep sign-in keys in: `.aws`, `.gnupg` and
  `.kube`; `.azure` in a user's folder; and in a `.docker` folder only `config.json`
  (`.docker` and `.azure` folders inside a project hold build files, which stay readable).
  Discovery still asks about all five, and an app may not export into them;
- the sign-in files of AI and developer tools (`.codex/auth.json`,
  `.gemini/oauth_creds.json`, `gh/hosts.yml`, `github-copilot/hosts.json` and
  `apps.json`), Apple key files (every `*.p8`, so a PICO-8 cart too, until the person
  reveals it), Terraform state (`*.tfstate`, `*.tfstate.backup`), `.my.cnf`,
  `wp-config.php`, `wp-config-local.php`, `wp-config.local.php`, `.yarnrc.yml`,
  `rclone.conf`, `.s3cfg`, `.boto`, `.dockercfg`, `kubeconfig` and `*.kubeconfig`,
  Maven's `.m2/settings.xml`, Wrangler's `.wrangler/config/default.toml` and hub's
  `.config/hub`, and copies of them;
- `auth.json` in any folder, except in a language's folder right below a translations
  folder (`locales/en/auth.json` is a translation file and stays readable;
  `services/messages/auth.json` is private);
- a name containing `password` or `passwd`, unless it ends as a document, as source code
  in a common language or as a web page or style sheet (`password-reset.md`,
  `ForgotPassword.tsx` and `passwords.py` stay readable; `passwords.json`, `.yaml`, `.txt`
  and other data or settings files are private);
- the credential files `.env`, `.envrc`, `.npmrc`, `.pypirc`, `.netrc`, `_netrc`,
  `.pgpass` and `pgpass.conf`, and the OpenSSH private keys `id_rsa`, `id_dsa`,
  `id_ecdsa`, `id_ed25519` and `id_xmss`, under their own name and every name that
  continues it with a character other than a letter or digit: variants (`.env.local`,
  `.env-dev`, `id_rsa_github`, `id_ed25519_sk`), backups (`.npmrc.bak`, `id_rsa.old`)
  and copies (`.env - Copy`, `.env (1)`, `.env~`, `id_rsa - Copy`);
- env files named for what they configure, `.env` after other text (`production.env`,
  `docker.env`, `app.dev.env`), with the same variants, backups and copies
  (`docker.env.bak`, `prod.env.old`, `api.env.local`);
- a copy of any of these, also read as its original. Windows Explorer names a copy with
  ` - Copy` (in the language Windows speaks) and a browser with ` (1)`, placed before the
  extension, which for a dotfile is its whole name (measured on Windows 11:
  ` - Copy.npmrc`, ` - Copy (2).env`, `docker - Copy.env`), so the name is also read
  without that marker: ` - Copy.npmrc`, `pgpass - Copy.conf` and `.env - Copy.local` are
  private like `.npmrc`, `pgpass.conf` and `.env.local`. A name is private when either
  reading is.

Three kinds of name stay ordinary, readable, searchable and indexed like any other doc:

- a template: `example`, `sample`, `template` or `dist` as a whole word anywhere after the
  credential name (`.env.example`, `.env.local.sample`, `.env.example.md`,
  `.env.example.txt`), or as the last word before a named env file's `.env`
  (`example.env`, `app.sample.env`). Only a whole word counts, so `resample.env` and
  `.env.examples` are private. A private key has no template form;
- the public half of a key, `.pub` (`id_ed25519.pub`, `id_rsa - Copy.pub`);
- a document or program about a credential file: a name that ends in prose (`.md`,
  `.markdown`, `.mdx`, `.mdc`, `.rst`, `.adoc`) or source code (`.go`, `.rs`, `.py`)
  after a word saying what it is (`.env-setup.md`, `.env.local.md`, `id_rsa-setup.md`,
  `id_rsa_test.go`), or right after the credential name (`.npmrc.md`, `id_rsa.go`), and
  the copy Windows makes of one (`.npmrc - Copy.md`).

Where a name could be either, it stays private. A backup with a document extension added
is the backup (`.env.bak.md`, `id_rsa.old.md`, `.env~.md`). An env file with a document
extension straight after `.env` is private (`.env.md`, `docker.env.md`): `.env.<word>` is
how env loaders name the file they read for the mode `<word>` (`.env.local`,
`.env.staging`), so nothing in the name says "document", while a document about it says
what it is (`.env.example.md`, `.env-setup.md`). So is a private key's name followed by
prose (`id_rsa.md`, `id_ed25519_sk.md`): the file is nothing but the key, and a note
holding one is named after it; code named after a key type is a program (`id_rsa.go`).
`.txt` is never a document extension
here: Notepad saves `.env` as `.env.txt`, and a file renamed in Explorer with extensions
hidden keeps its `.txt`, so `.env.txt`, `.npmrc.txt` and `id_rsa.txt` are the credential
file itself; only a template (`.env.example.txt`) is readable. Nor is a format a
credential file is written in (`.js`, `.json`, `.ts`, `.yaml`, `.sh`, `.ps1`, `.php`:
env-cmd reads `.env.js`, Symfony writes every secret to `.env.local.php`). Look-alikes
such as `environment.md`, `.envs`, `my.envelope.md`, `.envoy.yaml`, `id_card.md` or
`pgpass.md` stay ordinary files. Private keys kept outside `.ssh` are private too
(rules version `2026-10-15`, after the deletion benchmark found a deployment key shown as
an ordinary file): a key or certificate store file by its extension (`server.pem`,
`server.key`, `work.ppk`, `cert.pfx`, `.p12`, `.keystore`, `.jks`), and a key named for
its use (`deploy_key`, `signing-key`) with its backups (`deploy_key.old`, `.bak`); its
`.pub` half and documents or programs about it (`deploy_key.md`, `api_key.py`) stay
readable. The AI send gate also refuses any file whose content matches a secret pattern.

When the rules start hiding a name they used to index (CH-P2-08, 26 Sep 2026; rules
version `2026-09-26.3` added the copies, backups and named env variants), stored text
follows without a rescan. The first open of a catalog under new rules drops the indexed
text of every indexed file the rules now call private or protected (its full-text row,
its title/headings/links row and the link evidence drawn from it) and marks it private,
once per rules version (`hangar-db` `private_text`, setting `private_text_rules`). Search
and the project-context list re-apply the current rules to every row they read, and the
preview classifies the full path at every open, so text or flags an older build writes
back are not trusted either. A file with no indexed text (a `.env.local` at a project
root) gets its new flags at the project's next scan; until then those read paths, the AI
send gate and the editor already refuse it by name.

The pass only ever removes text, and only that of files the current rules call private or
protected. When the rules stop hiding a name (the documents about credential files above,
which the first rules of 26 Sep hid), the pass leaves its text alone; a file whose text an
earlier pass or scan already removed stays listed as private until its project's next
scan, which reads it again and indexes it (the resident scan that compares against the
last one and a full scan alike).

## Adapters

Adapters are declarative data.

Adapters may not:

- execute shell commands;
- execute JavaScript;
- execute Python;
- execute PowerShell;
- perform network calls;
- create mutation hooks;
- auto-delete;
- auto-backup;
- hide mutation logic.

## Protected Zones

Protected Zones always govern preview, reveal, indexing and AI-send policy.
They are excluded from recoverable-space estimates and ordinary cleanup
recommendations.

The mutation-enabled folder-emptying path has a separate, deliberately narrow
rule: a protected or sensitive entry may participate only when it is inside the
selected target, is proven locally mutation-owned (not shared/referenced
elsewhere), is disclosed by the protected-item preview, and the user confirms a
complete backup-and-hold operation. Its bytes must be covered by the verified,
content-bound backup before the move. A protected entry that fails any of those
checks blocks the operation.

Review & clean's delete can remove every file that belongs only to the project.
Private files, protected files and the Git history each need their own tick, off by
default, with a warning. `.ssh` and AI apps' secret settings are never deleted, files
other projects use always stay, and an AI app's delete never includes private or
protected files.

Reparse points are never followed and their targets are never read or changed.
For a confirmed folder-emptying operation, the link itself may be removed after
it is disclosed; revalidation must prove that it is still a reparse point at
execution time.

During early/read-only phases, Protected Zones block or limit preview and FTS.

Strong Protected Zones, including `.ssh` and app/system zones, cannot be revealed in the read-only extended inventory phase.

## Agents

Agents are not part of Phase -1, Phase 0, Phase 1, Phase 1.5, Phase 2 or Phase 3.

Phase 5 local automation is compiled only with `agent_automation`. The strict
`core` lane and the Code Hangar executable without the AI Connector contain no
local agent server. That package also excludes the `code-hangar.exe` CLI. Code
Hangar AI Connector contains that CLI as a separate thin binary; the CLI links no
catalogue, database, mutation executor, model runtime, MCP server or outbound
network client. The running Code Hangar AI Connector is the sole policy and
mutation authority.

The Phase 5 server must:

- use a protected-DACL Windows named pipe with remote clients rejected, never
  TCP/HTTP/DNS, claim the first instance before publication, prove client and
  server user/session/process identities, use bounded messages and deadlines,
  and cap live clients at 16 so a same-user connection flood cannot exhaust
  threads or memory (excess connections are refused, not queued);
- use protocol `codehangar-agent/2`; expose only broker `status` without
  authentication, and reject the retired `AgentPlanExecute` /
  `agent_plan_execute` method entirely;
- after writing a response, wait under the existing I/O deadline for the exact
  internal `codehangar-response-consumed/1` message sent only after the client
  validates the complete response and request ID. A missing or malformed
  acknowledgement is a connection-local failure: it releases the handle and
  bounded client slot and never repeats or changes application dispatch;
- publish only a no-secret `codehangar/automation-session/1` descriptor below the
  private app-data root. Bind it to the launch-specific endpoint, PID, process
  creation time, Windows session, user SID and executable image, hold its exact
  file without write/delete sharing for the live session, and reject reparse,
  cloud, hardlink, DACL or identity ambiguity;
- prove the exact live broker from that descriptor before a CLI process reads a
  token from Windows Credential Manager;
- authenticate every data request. Generic connected-app tokens are shown once
  and stored only as a BLAKE3 hash in the encrypted database. A CLI profile token
  is generated inside the Rust authority boundary, stored directly and verified
  under Credential Manager service `code-hangar`, account
  `automation-cli/v1/<profile>`, and never returned to the webview, command line,
  environment, stdin or CLI output; only its hash enters the database;
- restrict every request to explicit scopes and registered project IDs;
- require `read_body` or a short-lived UI grant before returning a file body;
- keep sensitive and Protected Zone policy authoritative after a read grant;
- make the CLI a fixed typed command surface with no generic method/JSON escape
  hatch and reject `--yes`, `--force`, raw credentials, plans, destinations and
  confirmation tokens;
- make `code-hangar help` the complete syntactic allowlist, without undocumented
  aliases or a missing-command fallback, and expose the live,
  scope/policy-filtered subset under `capabilities.data.cliCommands` using those
  exact command spellings. Older top-level broker capability labels are not CLI
  commands and must not be inferred as such;
- keep `cleanup_inspect` read-only and server-authored. Only the desktop may
  build the plan/risk report or mint the ten-minute opaque capability; bind the
  stored capability hash to agent/authority epoch, scopes, projects, policy,
  operation, target/native identity, scan generation, plan and risk digests;
- let `cleanup_request_review` consume that capability once only after fresh
  authentication, authority, scope, project, plan, risk and target revalidation.
  Atomically create at most one pending request and its audit record; an exact
  `clientRequestId` retry returns the first request, while conflicting reuse is
  refused;
- return `awaiting_human` and `executed: false` for a queued CLI cleanup request.
  The CLI may not approve, resolve or execute it. Apart from the `ask` requests of
  AI total control v2 (below), it exposes no delete, permanent delete, Recycle Bin,
  restore or Recovery-cleanup command. The human still
  chooses mode/destination/protected-data/link-hold decisions and completes the
  desktop's native confirmations and executor revalidation;
- expose no new final-removal filing to agents. A legacy persisted
  `final_remove` request remains visible so the owner can reject it or enter the
  local immutable project/batch review; resolving that old row still deletes
  nothing by itself. Actual removal requires an object-complete recovery proof
  and fresh confirmation bound to the exact batch. The local owner's
  final-removal flow has no persistent global enable switch;
- treat Jev, Codex, the caller and every other model as advisory only. Model
  output cannot create eligibility, mint a capability, choose a destination,
  pass a link hold, approve a request or authorize mutation;
- revoke the token, increment its authority epoch and revoke every active read
  grant together, so pre-revocation inspection capabilities and queued authority
  cannot survive a recheck;
- permit the credential-free owner revocation verification only for the exact
  consumed QA inspection/request pair bound to
  `owner-qa:<profile>:<96-random-bits>`. In one transaction it must prove the
  request rejected and unexecuted, the agent disabled, the authority epoch
  advanced exactly once, no live read grants, the exact atomic human
  `request_rejected` audit at the request's resolution time, and an allowed
  revoke audit after that rejection. Automatic expiry and an old revoked row
  shadowed by an enabled or provisioning row with the same canonical CLI name
  must fail. It returns fixed booleans only, uses one generic refusal for every
  mismatch and records at most one successful verification audit for the exact
  proof. No MCP tool may map to this CLI-only guest method. Run it before Forget
  removes the request evidence. Credential Manager absence is a separate check
  and can never prove server-side revocation;
- record method, agent, result and timestamp without storing response bodies or
  file content in the activity log.

Agents remain incapable of bypassing OperationPlan, Protected Zones, locks,
read gates, project scopes or the mutation journal.

The Windows identity checks and private ACLs block remote, cross-user,
cross-session, stale-process and endpoint-squatting attacks. They are **not** a
sandbox between processes already running as the same Windows user. A hostile
same-user process may be able to read that user's Credential Manager entries or
invoke operations available to that account. A stolen paired credential remains
limited by live server-side scopes/projects/policy and still cannot execute
cleanup through the CLI, but Code Hangar does not claim containment after the
Windows account is compromised.

The exact CLI command, output and exit-code contract is documented in
[`docs/phase_5_local_automation.md`](docs/phase_5_local_automation.md). Source
implementation does not by itself prove installer staging, PATH ownership,
signing or installed end-to-end acceptance; those remain separate release gates.

## Connected AI apps (MCP)

The connected-AI-app surface lets the AI apps Code Hangar catalogs read — and,
when the user opts in, annotate — the curated knowledge (comments + a no-bodies
project context) over the Model Context Protocol. It is compiled only into the
dedicated `code-hangar-mcp` binary and the `hangar-mcp` / `hangar-appconfig`
crates. The strict `core` lane and the Code Hangar desktop executable without the AI
Connector contain none of it; no member of their dependency graphs links these crates
(CI-asserted via the targeted `code-hangar-desktop` cargo trees).

> **Superseded in part.** This section records the original connected-app decisions.
> Where it says the surface has no file-body tool, that its tools never see file or
> session contents, or that an app can't ask for a delete, the section **AI tools as
> clients (v3)** below now governs (owner decisions of 13 Oct and 13 Nov 2026): one-click
> Connect grants every scope, `read_body` included, for the projects the person chose;
> file contents are reachable through `call_app_action` (`file_preview`); private and
> protected files stay hidden unless the person says yes in a Windows question, and
> `.ssh` never; reversible changes run only while "Let AI apps make changes" is on and
> "Pause all AI changes" is off; a move or delete always waits for the person's
> confirmation; and an app may ask for a permanent delete of an item in a recovery folder
> or a backup, which the person decides. The older bullets are kept as the history of
> those decisions.

The server must:

- speak JSON-RPC 2.0 over **stdio only** — one short-lived child process, one
  peer, no socket, port, listener, TCP or HTTP. stdout carries only framed
  JSON-RPC; every diagnostic goes to stderr;
- require its per-app token in `CODEHANGAR_MCP_TOKEN` and fail closed without it;
- open the same DPAPI-wrapped encrypted database as the desktop app, binding it
  to this Windows user (another user or machine fails to open it);
- translate every tool call into an agent request dispatched through the SAME
  authenticated, scope- and project-gated, audited path as the named-pipe
  server. The `code-hangar-mcp` process pins the one allowlisted catalogue and
  opens the shared `AppState` needed by that dispatcher; the `hangar-mcp`
  protocol adapter neither opens an arbitrary database nor issues raw queries,
  and it re-implements no policy;
- gate reads on the `comments_read` scope and writes on the `comments_write`
  scope **and** the global `comment_write_enabled` toggle (default OFF); with the
  toggle off every write is refused while reads still work;
- assign a written comment's author/source from the authenticated agent name,
  never from the client, so an app can never forge a human (`user`) record; the
  name `user` is reserved at registration;
- let an agent add and manage only its OWN comments — never edit or delete a
  human comment or another agent's (`guard_comment_actor`);
- expose no comment-deletion tool (deletion stays human-UI-only) and no
  file-body tool or resource (the `read_body` path is never linked here).
  *Superseded by AI tools as clients (v3): file contents are reachable through
  `call_app_action` with the `read_body` scope.*

Beyond comments, the connector exposes a fixed set of pre-cooked, **read-only,
body-free** discovery tools so an app can learn a project's main functionalities
without ever seeing file or session contents (these dedicated tools stay body-free;
since v3 an app holding `read_body` can read file contents through `call_app_action`,
see below). They are gated by the
`read_structure` scope (catalog, context files, navigation tree, folder
explanations, Git status, adapter list, and the app's own request list —
`list_my_requests`, which returns only the CALLING app's queued/approved/denied
requests and their status, never another app's data), the granular `read_graph`
scope (project graph map, node relationships, orphan/duplicate candidates), or the
existing `history_search` scope (redacted session search — never the full
transcript). Each is project-scoped (or, for `list_my_requests`, own-app-scoped),
and the surface is fail-closed against cross-project leaks:

- `list_catalog` intersects the full project list with the agent's grants, so an
  app never learns of a project it was not scoped to;
- `explain_folder` resolves the folder's owning project and enforces membership
  **before** returning (the underlying lookup is keyed by nav id and does not
  check membership itself);
- `node_relationships`, `list_duplicate_candidates` and `confirm_duplicate_group`
  drop any row owned by an un-granted project (a duplicate group's members can
  span projects), recomputing counts and reclaimable bytes after the filter. The
  `node_relationships` tool and app action share one filter, and edge/issue
  `evidence` text (copied from the linking file) is returned, there and in
  `get_project_graph`, only to an app that also holds `read_body`;
- `get_project_graph` drops any node, edge endpoint, issue, `shared_project_ids`
  entry or "inventoried by N projects" detail belonging to a project outside the
  grant — the graph can otherwise pull in cross-project duplicate/workflow edges —
  and scrubs the machine-wide counts (shared-cache / duplicate-model tallies) out of
  the surviving issue and edge evidence/target text;
- `search_sessions` sanitizes every hit, clearing the other-project absolute paths
  and retaining only granted project ids, so a multi-project session never reveals
  the existence, ids or on-disk locations of un-granted projects;
- the global "lost project" scan, the global orphan scan, the dashboard rollup,
  cross-project quick-open, and any tool returning a file/session body
  (`file_preview`, `file_reveal`, `search_documents`, `session_preview`) are
  deliberately **not** exposed — they cannot be meaningfully project-scoped or
  they leak bodies. No advertised tool maps to the plan-build, plan-execute or mutation methods (asserted in
the connector tool-list test). Since the owner decision of 13 Oct 2026, file contents are
reachable through `call_app_action` (below), with the `read_body` scope and the app's
projects; private and protected files stay hidden there. A file also held by a project
nested inside the app's that it wasn't given is refused there and by the CLI's
`markdown read`, unless the person approved a read grant for that exact file. Without
`read_body`, no `read_structure` action returns text derived from file contents:
`project_context_summary` omits the README title and excerpt and the run commands read
from manifests, and `search_documents` matches only paths and file names, with no snippet.
`project_checks_detect` offers checks from manifest file names alone (package.json offers
npm test and npm build whatever its scripts; pyproject.toml offers pytest), never parses a
manifest, and hands out a fingerprint built from the manifest's size and modified time in
place of its bytes; `project_check_approve`/`project_check_run` take that fingerprint, while
the approval itself stays stored against the content fingerprint, so any change to the
manifest's bytes still withdraws it. `edit_snapshots_for_node` blanks each old copy's
`blake3Before`/`blake3After`, and `project_review_checkpoints` its `gitFingerprint`. Nor does
any `read_graph` answer carry something read or hashed from a file's bytes:
`get_project_graph` keeps only the node details its path, kind and memberships give (an
explicit allowlist; a model header's architecture, names and tensor counts need
`read_body`), and `list_duplicate_candidates`/`confirm_duplicate_group` keep the groups
(which files are duplicates is the finding) with `hashPartial`/`fullHash` blanked (keys kept, so typed clients still parse).

The total-control tier toggle (`mcp_full_control_enabled`, default OFF, heavily
signposted behind a double confirmation) gates a strict *request* model — the
agent never executes a privileged action itself:

- With the toggle OFF, the `request_comment_change` tool is refused outright; the
  connector exposes only the read/own-comment-write tools above.
- With it ON, a trusted agent may only FILE a pending request to edit or delete a
  comment it could not otherwise touch (e.g. a human's). Filing changes nothing.
- A human reviews each pending request in Code Hangar and approves or rejects it.
  On approval the app performs the action AS the user (`actor = "user"`) — only
  then — after offering a prior backup of the comment to a safe, user-chosen
  folder (written and verified before the change). The agent's identity never
  reaches `guard_comment_actor`; the user's explicit in-app decision does.

Apart from the AI total control v2 requests below, the MCP catalogue does not contain
`request_backup_protected`, `request_move_to_holding`, `request_permanent_delete`, a
plan method or a generic method escape hatch. The packaged CLI's `cleanup_inspect` then
`cleanup_request_review` flow keeps its short-lived one-use capability bound to current
authority, policy, target, plan and risk evidence. Approval and execution of every
cleanup remain in the desktop.

### AI tools as clients (v3)

Owner decision of 13 Oct 2026 (`docs/ai-as-a-client-v3.md`): a connected AI tool gets the
same functionality as the person; only irreversible actions wait for the person, programs
are asked about the first time, private files follow the person's own reveal rules, and the
tool's own permissions stay with the person. Implemented so far: reading and the first
reversible changes.

- One closed table (`crates/hangar-api/src/ai_client_surface.rs`) classifies every window
  command of the AI Connector build as Free, Run, Private, Authorise, Never or WindowOnly. A
  test fails when a window command is added without a rule. Never covers the tool's own
  permissions and access (registering, revoking, read grants, connecting apps), Pause, the
  "make changes" and comment-write switches, answering requests and saved-key answers.
- An AI tool calls one action by name (`AppAction`: MCP `call_app_action`, CLI
  `code-hangar app call <action> --args <json object>`); `list_app_actions` / `app list`
  shows what it can use. An action outside the table, a Never or WindowOnly action, an
  action not offered yet, a wrong or extra argument, a missing scope or a project, node or
  folder outside the app's projects is refused before anything runs. Lists are filtered to
  the app's projects.
- Connecting a supported AI app with Connect (owner decision of 13 Nov 2026) grants every
  scope, for the projects the person chose; the scope picker remains only for tools set up
  by hand. A scope says what the app may ask for, never what runs unasked: changes still
  need "Let AI apps make changes" on and Pause off, and everything below that waits for the
  person still waits.
- Offered now (reads): projects, project details and context, the folder tree, Git state,
  folder explanations, item paths and relationships, file contents (`read_body`; private
  and protected files stay hidden, and the read isn't added to the person's recent items)
  and search within one project.
- Changes (offered now: adding a folder, scanning a project, a backup into the AI backup
  folder, pins) need the app's scope, "Let AI apps make changes" on and "Pause all
  AI changes" off, and run in the desktop with no question, like the person's own. In the
  desktop they run under the same policy lock as the switches, and once it holds the lock the
  app's access is read again (still enabled, same access generation) and the change's checks
  repeated, so a revoke or a withdrawn project that landed while it waited wins. From the MCP server process
  their arguments are checked first, then they are queued as an `ai_action` request (at most
  10 open per app, counted in the insert) and the desktop's worker carries them out with
  every check repeated against the app's access at that moment; the MCP tool waits for the
  result. Adding a folder keeps every rule of the AI folder checks above.
- Also offered: Code Hangar's own state (security, protection rules, the AI switches, AI key
  status but never a key, usage) and settings other than the tool's own permissions (work
  level, WSL, word explanations, revoking internet use, refreshing, pausing a folder of its
  own projects — which excludes that paused folder's unread links from cleanup checks, with an explicit warning when a cleanup check runs — and the move/delete confirmation mode). Settings that protect the person can
  only get stricter: an app can turn tool re-asking on, never off, and can lower or set the
  AI allowance warning, never raise, remove or reset it. The AI backup and recovery folders
  (where AI apps' backups and moves go) are always the person's Windows question, naming the
  app, with every folder check. Pinned items,
  recent items and folders are listed only for the app's projects. Every change runs under the
  policy lock (reads don't need it). The lock is re-entrant for the thread holding it
  (`PolicyGate`): other threads wait as for any mutex, and an action that calls a function
  taking the lock itself can't wait for itself. Work
  that would hold the lock for long is not offered (database compaction); a project check
  holds it while it runs, so Pause waits for that run to end.
- Private files (`file_reveal`, `allow_private_reads`, scope `read_body`): the person's own reveal
  rules per app. Without a live permission the request is queued and the desktop's Windows
  question names the app, the file (or project) and that the contents, passwords included, go
  to that app. A Yes records only a permission in `ai_private_grant`: one file, one use, 2
  minutes; or one project until the desktop closes (withdrawn whenever the desktop starts, at
  most 8 hours). Private files are read only while Code Hangar is open: the desktop writes a
  "still open" signal every 5 seconds and a permission counts only while it is under 15
  seconds old, so quitting Code Hangar ends them within seconds, and closing its window
  (even when Code Hangar keeps running near the clock) ends them at once. The person sees the live
  permissions in Settings and can Stop any. A question is asked only when a Yes could show
  something (checked in memory, never returned). The contents are read only when the app calls again and are returned to it
  directly; they are never queued, stored in a request, audited or searched. Revoking the app
  revokes its permissions. Files inside .ssh never enter the catalogue, so an app can't name
  one. Pause or "make changes" off stops new questions. The MCP tool waits for the answer and
  returns the contents in the same call.
- Programs: an AI app can read the detected project checks and a project's tool shortcuts, but
  approving a check (`project_check_approve`) is always queued for the person's Windows
  question, which names the app, the project, the check, its command and its risk disclosure and
  says Code Hangar can't watch or undo what it does. Only an approved check runs
  (`project_check_run`, scope `execute_plan`, "make changes" on, Pause off). Opening a tool
  (`open_project_cli`) keeps the tool's own first-time Windows question; when an AI app caused
  it, the question says so instead of "Choose Yes only if you just asked for this", and the
  quick-Yes guard applies. Each run of a check asks Windows too; that question also says when
  an AI app asked and uses the guard. Opening a file of the app's projects with its default
  program (`open_node_external`, scope `execute_plan`, "make changes" on, Pause off) keeps the
  person's own Windows question every time; when an AI app asked, it says so, warns that Code
  Hangar can't watch or undo what the opened program does, and uses the guard. While such a
  question is open, the policy lock is held, so Pause waits for the answer.
- The project graph, unused files, duplicates, a duplicate group and comments are the dedicated
  tools' own answers (`run_automation_method`), with their cross-project filtering and scopes;
  comment writes keep the person's comment-writing switch. Cleanup checks, risk reports and the
  protected-file preview are built by Code Hangar from a node in the app's projects (an app can't
  hand in a plan of its own) and change nothing.
- Editing files: an app may save new text only into a file of its projects that is shown
  normally (never a private, protected or unreadable file), only when `expectedContent` still
  matches the file, and through the person's own verified write, which keeps the old text as a
  previous version first (origin `ai_app`, shown as "Before an AI app's change"). Putting an
  old copy back (`edit_snapshot_restore`), undoing an AI edit session (`undo_ai_edit_session`)
  and changing one recognised settings value (`apply_value_edit`, with its expected hash and
  value) follow the same file rule and also keep the replaced text first, so each can be
  undone (they are recorded as a restore or a value change, like the person's); the old
  copy's link to its file is refreshed before the check, so the file checked is the file
  used; comparing an old copy shows file text and needs `read_body`. Showing an item or
  project in File Explorer (`reveal_*_external`) opens nothing else.
- Putting files back from a recovery folder is reversible and needs no confirmation: an app may
  list and restore only items whose original path lies inside one of its projects, through the
  person's own restore (fresh mutation token, verified copy).
- Deleting Code Hangar's own data is always the person's Windows question, whatever the
  confirmation mode, and never runs straight away: the previous versions kept of a project's files
  (`project_versions_delete`), removing a project from the list (`projects_unregister`; its
  files stay, its notes are always kept for an AI request, and the question says its review
  history goes and every AI app, the asker included, loses access) and an AI note on a file
  (`ai_annotation_delete`). Start over and kept notes of removed projects are not offered to
  AI tools.
- Permanent deletes (owner decision of 15 Oct 2026): an app may ask to delete permanently an
  item in a recovery folder (`mutation_final_remove_start`) or a backup
  (`mutation_delete_backup_start`) that came from its projects: every original path decides
  by the deepest project holding it, compared on normalised paths (a backup by every file its
  list of files on disk names, read with the delete's own no-follow checks), so a nested
  project it wasn't given counts against it. Nothing is deleted or asked when it asks: the
  request waits in one list (one request per item; at most 200 per app, which don't use up the
  app's ordinary limit of 10; they never appear in the request list and can't be approved one
  by one there). The person deletes the list at once in
  Settings: recovery items through Recovery's own permanent-delete review, limited to the
  asked-for items with whatever must go together with them, and its Windows question; backups
  after an in-app confirmation and one Windows question naming every backup, its size, the app
  and the files it is the only copy of, each deleted only if its facts are unchanged. The
  requests whose items were deleted are then closed as done; an item the person put back
  instead is closed as not deleted. A setting, "Let AI apps delete permanently", is off by
  default, marked dangerous and recommended against, and stays on until the person turns it
  off; turning
  it on takes two in-app warnings and a Windows question, both saying how many items already
  in the list will then be asked about, and no AI app can reach it. With it on, each permanent
  delete an AI app asks for is the person's Windows question at once, as when they delete in
  Code Hangar (naming the item and what must go with it, or the backup with its size and the
  files it is the only copy of; a quick Yes is asked again), then runs through the same engines
  (refused when anything that must go together with it isn't the app's); the setting is read
  again under the policy lock where the delete starts, and a recovery-folder delete is started,
  not waited for, so Pause stays instant.
- Moving and deleting as app actions (`mutation_move_start`, `mutation_delete_start`) are filed
  as the v2 `ai_move` / `ai_delete` requests and follow every v2 rule above (the person's
  confirmation mode, a delete asked twice, files with secrets kept); they never run straight away,
  even in the desktop.
- Nested projects: a project inside one of the app's projects that the app wasn't given keeps
  its files' contents and changes to itself (their names and paths show in the outer project's
  tree and lists, as before). Its files can't be previewed, revealed (a project-wide private
  permission never covers them), searched (their snippets are left out), listed as context
  files or edited, their version history isn't listed, their
  recovery items can't be put back (the deepest project holding the path decides) and are
  left out of the restorable list, and the outer project can't be summarised whole.
- File actions an AI app asks for (backup, restore, file edits, deleting versions, removing a
  project) never wait behind a running scan while holding the policy lock: they are refused as
  busy and the app tries again, so Pause stays instant.
- The app's own AI (explain, review, rewrite proposals, walkthroughs, follow-ups, AI notes,
  project summaries, the chosen provider and options, never a key): only for files of the app's
  projects shown normally (private and protected files are never sent; `read_body`). The AI
  app's server is built without online AI and has no network, so these reads go to the window
  as `ai_action` requests that the window's worker runs at once, each in its own thread, with
  the app's access, scope and projects checked again. On every path (the window, the AI app's
  server, the paired CLI) they need Pause off and "make changes" on, and they are checked
  again before the send question. Each ends approved
  or failed straight from claimed (never back to waiting, so it can't run twice, also on a
  panic or an answer too large to hand back), and the window closes any a previous session
  left started. Every request an AI app makes (MCP server or paired CLI) marks the Windows
  questions it causes as AI-caused. Sending text to an online AI keeps the person's Windows question; when an
  AI app caused it, it says so (and that the answer goes to that app), names text the app
  chose as such, and uses the quick-Yes guard. An AI app never triggers the first
  "connect to the internet?" question: until the person has allowed it, its online requests
  are refused. The model is always the person's choice.
  An AI app can never change which AI Code Hangar uses: setting the mode, address, model or
  format (`ai_provider_set`), testing an address (`ai_provider_test`), switching between the
  person's options (`ai_general_option_use`) and changing where the second opinion is sent
  (`decision_provider_set`) are refused before anything is read or saved, and the app is told
  to ask the person to change it in Settings › AI assistance (review of 25 Nov 2026, which
  replaces the owner decision of 15 Oct 2026: an app that set a local address of its own
  would have received whatever the person later asked the AI to explain, in any project). An
  app may read the choice (`ai_provider_get`). Keys never pass through an AI app: General AI keeps a list of keys in
  Credential Manager, one per service, each sent only to the origin it was saved for, so a
  changed address never receives another service's key and never loses one (saving a key for
  one service keeps the others; Windows asks before a key is replaced). An app that needs a key
  asks (`request_key_entry`: General AI, Jev at TypeSafe or Jev at OpenRouter). For General AI
  the online address saved at that moment is recorded in the request, server-side, and the key
  is saved for that address whatever the address is later. The window then opens Windows' own
  credentials window (CredUI), in its own thread, naming the app and exactly where the key will
  be sent; the person types the key there and it goes straight into the key store (its buffers
  wiped), never through the web page or the AI app. Closed, it stays in Settings with a button
  that opens the same window again. The request closes once a key is saved for what was asked,
  telling the app only that. Saving,
  clearing and moving keys to another address stay the person's (classified Never).
- The CLI authority guard allows exactly `AppAction` and `ListAppActions` in addition to
  its fixed methods; `--params`, `--json-params`, `--yes` and `--force` stay refused.

### AI total control v2: folders, backups, moves, deletes and folder changes

Owner decision of 12 Oct 2026 (`docs/ai-total-control-v2.md`): AI tools may ask for
everything Code Hangar can do, keeping its guard rails. With the total-control tier ON
and Pause OFF, a connected app (MCP `request_add_folder`, `request_backup_files`,
`request_move_to_recovery`, `request_delete_files`, `request_setting_change`) or a
paired CLI profile (`code-hangar ask add-folder|backup|move-to-recovery|delete-files|folder-change`)
may FILE these requests, and read the settings below (`get_ai_request_settings`,
`code-hangar ai-settings`). The tools are advertised only under total control with Pause
off; `request_delete_files` carries `destructiveHint: true`.

- Filing changes nothing. It writes one `agent_request` row of kind `ai_add_folder`,
  `ai_backup`, `ai_move`, `ai_delete` or `ai_setting`, after checking total control,
  scope (`read_structure`; backup, move and delete also `build_plan` and `execute_plan`)
  and the app's projects (a node outside them is refused). Filing is a write, so Pause
  refuses it, and a tick of the desktop worker while paused or with total control off
  asks nothing and leaves requests waiting; a pause during an open question also leaves
  that request waiting. One app may have at most 10 of these requests open, counted in
  the same transaction as the insert, so it can't flood the person with questions.
- Folders are compared in one spelling worked out by Windows' path rules from the text
  alone, never by raw spelling: separators, `.`, `..` and trailing dots and spaces are
  resolved, a network, device or relative path is refused, and a short 8.3 name is refused
  (only the disk could expand it). Nothing here opens the disk, so a folder swapped for a
  link to a network share is never contacted by the check. That spelling is what is stored.
- A folder to add must not be too broad to be one project (a drive root, the user folder
  and its Desktop, Documents, Downloads and OneDrive, `Users`, `Windows`, `Program Files`,
  `ProgramData` or AppData), and must not be, sit inside or hold a folder already in Code
  Hangar or the backup or recovery folder for AI requests. So adding a folder never
  hands the app a project the person kept from it, never turns a paused one back on and
  never exposes its own backups. It also must not be, sit inside or hold any folder where
  Code Hangar keeps the person's data: every recorded backup destination, every place files
  were moved to a recovery folder, and the folders of removed projects whose notes were kept. Only the person gives an app access to an existing
  project. The check runs at filing and again before the folder is added.
- No delete, Recycle Bin move or move to a recovery folder, by the person or asked by an
  app, takes a copy Code Hangar is keeping (`hangar_mutation::held_copies`). A live backup
  whose folder is outside every project holds its whole folder; one inside, at or around a
  project holds the files its list names and the list itself, so a backup made into a
  broad folder doesn't freeze the projects beside it. A list that can't be read (deleted,
  or its drive unplugged) holds the whole folder when it is inside a project, and
  everything in that folder outside the projects when it holds projects: never the
  projects themselves and never another drive. Delete backup waits until the list is back.
  When the list is proved gone from a folder Code Hangar can read, Recovery offers Forget
  this backup: Windows asks first, nothing is deleted, and Code Hangar stops protecting
  the files in that folder. If the backup held the only copy of files deleted earlier, the
  question says how many, and whether some of them went to the Recycle Bin and may still
  be there, and the person must tick that they understand. A list that can't
  be read right now (a drive unplugged, access denied) is never offered Forget, and a
  connected AI app can't ask for it. A recovery folder
  with files still in it is held whole. Held files are left in place and counted as "in a
  backup or recovery folder Code Hangar keeps"; Edit, AI Rewrite and the Viewer refuse to
  save into one. Paths are matched under the spelling Windows resolves them to (short 8.3 names,
  letter case, `subst` drives), and a new project is stored by its long name. A new
  backup or recovery folder is refused inside the folder being cleaned or inside another
  project (for a recovery folder, a project that is a whole drive doesn't count).
- Start over › Erase Recovery too waits while a write is unfinished: a project file whose
  save was cut off settles only through a later save made from the whole text or a put
  back, and an AI app's settings file whose change was cut off settles only when it reads
  as valid, still holds every top-level key the change left untouched and, when its
  `projects` list held two or more entries, still holds at least one. Until then the
  refusal names the file and offers Keep Recovery, which loses nothing.
- Every question Code Hangar asks in Windows goes through one place
  (`hangar_api::native_question`). It is owned by the main window, so it opens in front of
  Code Hangar on the same monitor, whenever that window is visible and answering; otherwise
  it opens topmost and in front. It is never answered for the person, and a test run
  refuses it instead of opening it. Tests that link `hangar-api` refuse to build with
  `--release`, where that test-run check doesn't exist.
- Shrink Code Hangar's data file never runs while the list is open: the person asks, in
  Settings (which restarts Code Hangar) or from the suggestion (which waits for the next
  start: after Exit Code Hangar in the tray, or a Windows restart); Code Hangar shrinks
  the file before it opens anything, and says once what it freed. Closing Code Hangar
  during the shrink leaves the file as it was. Code Hangar may suggest a shrink when at
  least 500 MB and a quarter of the file are unused; it never shrinks on its own, and an
  AI app can neither read the suggestion nor answer it.
- Only the running desktop carries a request out, as the person, through
  `agent_request_resolve`: it re-authorises the app, claims the row once
  (pending to processing) and audits the outcome. The MCP server and the CLI never
  execute anything.
- Destinations are never the AI's. Backups go to the person's backup folder for AI
  requests and moves to the recovery folder for AI requests, both set in Settings; with
  no folder set, filing is refused. A request can propose a folder (`ai_setting`), confirmed
  by a Windows question showing the current and the new folder; since the owner decision of
  13 Oct 2026 an app may also set it directly as an app action (`set_ai_request_folder`),
  with the same folder checks. The person's own change in Settings is confirmed in Windows,
  from Windows' folder picker.
  Each folder must be an existing plain local folder (`pin_local_user_path`) outside every
  project in Code Hangar, so an app can't read or delete what was moved there, and the two
  folders must be separate, neither inside the other. Nothing an app can call changes its
  scopes, Pause, the total-control or comment-write switches, or grants internet use; the
  only scope change is that a new folder it adds joins its own projects.
- Confirmation:
  - Adding a folder and making a backup need no confirmation (owner decision of 13 Oct
    2026): they move and delete nothing. No form is sent to the AI app and no Windows
    question is shown for them.
  - Moves, deletes and folder changes are never confirmed in the AI app. Moves and
    deletes use a Windows question (the default) or wait in the request list, as the
    person chose; approving from the list raises the native question as well. A delete
    is asked twice: a first Windows question naming the app, the folder, the way and the
    file count, which for a way without a backup says how to keep a copy, and then the
    delete's own question with the exact list.
  - An AI app chooses when its questions appear, so one may pop up while the person is
    typing, and a typed "y" answers Yes. Every question the worker's thread shows while
    carrying out AI requests, the delete's own question included, runs inside
    `AiCausedQuestions` and through `guarded_yes`: a Yes counts only when it comes at least
    1.5 seconds after the question appeared, a quicker Yes is asked again, and three quick
    Yeses count as No. The worker prepares no question while another Windows question is
    open, asks nothing once Pause is on, and a question Windows can't show closes only
    its own request.
- Execution keeps every existing gate. Backups and moves run the same plan, mutation
  token, verified backup and move code as the person's own, with private files excluded;
  a move backs up first. A delete runs Review & clean's delete check, which keeps files
  with secrets, files other projects use, links and open files in place; only the grant
  from the delete's own native question with the exact list starts it. *Delete
  permanently* is Review & clean's "Delete permanently, no backup" mode, and the Yes to
  that question, which says it can't be undone, is the acknowledgement. A blocker
  rejects the request with its reason.
- The app learns the outcome: the MCP tool waits up to 90 seconds and reports it;
  otherwise `list_my_requests` or `code-hangar requests` shows it.

The remaining non-cleanup requests are queue-only and human-approved:

- An AI key is never sent by an app. `request_key_entry` (above) is the only way an app
  can get a key set up: it asks, Windows' own key window (CredUI) opened by the desktop
  lets the person type the key straight into Code Hangar's key store, and the app never
  sees it. The older `request_key_save`, which let a connected app send a key that was
  held in memory until the person confirmed twice in Settings, was retired on 31 Oct 2026:
  no MCP tool, agent method, CLI action or desktop command accepts a key from an app any
  more. An old `key_save` request still waiting in an existing catalog is closed as no
  longer supported, without saving anything; there is no key to recover or forget, because
  those keys were only ever held in the memory of the process that received them.
- The connector does **not** advertise or dispatch a `request_file_access` tool over
  MCP: its approval would mint a per-node read grant that no MCP tool can redeem (no
  file-body tool was exposed then; since v3, file contents come through
  `call_app_action` with `read_body` instead), so it was a dead end. The backend `RequestReadBody`
  method remains only for the in-app surface. Because filing any request writes a
  pending-request row, `RequestReadBody` — like every other `Request*` method — is
  classified as a write, so the read-only "panic switch" refuses to queue it too.
- Filing any write/mutation request is refused while the global read-only "panic
  switch" (`mcp_read_only_mode`) is on, and at approval the agent's queued authority
  is re-checked — a revoked, disabled or narrowed agent's request is dropped, never
  executed.
- `tools/list` is computed **per app token**: the advertised catalog is filtered to
  tools for which the app has the resolved scope and feature tier. An unresolved
  or revoked token is shown an empty catalogue. Live write policy, pause state and
  every authority check are enforced again on each `tools/call`; catalogue
  filtering is a UX aid and never the authorization gate. The current MCP
  capability omits `tools.listChanged`; clients that cache the catalogue must
  reconnect after a permission or toggle change. A stale displayed tool still
  cannot pass the live `tools/call` authorization checks.

The shared internal protocol retains the legacy cleanup request enum values so
old clients receive a fixed denial and old persisted pending rows remain
reviewable. New filings through those values are refused before parameters,
targets or database rows are examined. This prevents a raw named-pipe client
from bypassing the CLI inspection capability and its idempotent request path.

**Controlled architecture deviation for this candidate.** The connector binary
(`code-hangar-mcp`) currently links `hangar-api` with `agent_automation`, which
transitively links `hangar-mutation`, even though the fixed MCP catalogue exposes
no cleanup or executor tool. This is a deliberate, documented departure from the
earlier mutation-free sketch. It is accepted for this release because the fixed
tool mapping and shared dispatcher make those executors unreachable from MCP;
the dependency graphs of the strict `core` lane and of Code Hangar without the AI
Connector exclude connector crates; the static dependency guard enforces that
separation; and MCP ships only with the optional Code Hangar AI Connector. A future feature split should give the body-free MCP
adapter a mutation-free API dependency before its authority surface is expanded.

Auto-registration into a host's config (`hangar-appconfig`) backs up the
existing file and verifies the copy, refuses to overwrite an unparseable config,
round-trip merges only the `code-hangar` entry (preserving every other key and
JSON order / TOML formatting), and writes atomically (temp + fsync + rename +
verify). Every config, backup, state and temporary input is capped at 8 MiB
before parsing or serialization. The implementation holds and revalidates the
same target object. Its Windows share mode prevents an ordinary pre-existing or
new write handle from coexisting with a mutation pin; it also rereads and
compares the bytes immediately before the delete/promote step, so an ordinary
in-place concurrent edit is preserved and makes the operation fail closed instead
of being replaced by a stale snapshot. A writable file mapping deliberately
created earlier by a hostile process under the same Windows account is part of
the same-user compromise limit above, not a claimed containment boundary. The token
lives in the host config `env` in plaintext, so it is a
same-Windows-user secret; each host gets its own token, and revoking removes both
the database credential and the config entry.

## Local graph parsing

Phase 6 workflow parsing is local-only, bounded to explicit candidate paths and
a strict per-file byte limit.

- Sensitive files, Protected Zones, reparse points and cloud placeholders are
  never opened by the graph parser.
- Workflow JSON is treated as data. Code Hangar never runs workflow nodes,
  scripts, plugins or shell commands.
- Model files are classified from local path and extension metadata. GGUF and
  safetensors may read only bounded header bytes for local summaries; model
  tensor payload/body bytes are not read during graph construction.
- Duplicate model warnings may read only the bounded first 64 KiB hash already
  used for duplicate candidates. Full model hashes are never computed
  automatically while opening the graph.
- Shared cache warnings are conservative diagnostics based on local path shape
  or existing project membership. They never mark bytes recoverable by
  themselves.
- Derived graph edges and issues are advisory index metadata and never grant
  mutation permission.

## Gate 3 — mutation (feature-gated; every irreversible action is an explicit, reviewed choice)

- **The elevated helper's release identity rests on the owner's offline root key and exact
  hashes, not on a publicly trusted Authenticode chain.** Every release launch (parent and
  helper, both directions, and the guardian) and `code-hangar-release-verify` require
  `code-hangar-release-manifest.json` with a valid RSA-PSS signature from the root embedded at
  compile time (`CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX`), the canonical parent/helper
  names in that manifest's directory, and the exact SHA-256 of each image as pinned by the
  manifest. A missing, unsigned, forged or edited manifest, a hash mismatch, a wrong name or
  location, or a build without a root key refuses before UAC. The pipe, nonce and key exchange,
  PID/session/start binding, guardian identity and identity policy are unchanged. Authenticode
  is informational: absent, self-signed, untrusted-root, expired or revocation-unavailable is
  accepted (the release ships with a self-signed inner signature that users' PCs do not trust);
  a present signature whose digest no longer matches the file (`TRUST_E_BAD_DIGEST`) or a
  certificate that is explicitly distrusted or revoked is refused. Development and QA identity
  policies are not weakened. Residual risk: Windows shows no verified publisher (UAC and
  SmartScreen warn), so the publisher name is not a user-visible trust signal; integrity of the
  exact shipped bytes still depends only on the owner's offline private key.
- **The exact hashes do not cover DLLs, so the elevated helper only loads DLLs from System32.**
  Its first act in `main()` is `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` (it exits
  without doing anything if that fails), and it is linked with `/DEPENDENTLOADFLAG:0x800`
  (`crates/hangar-mutation/build.rs`, also applied to `code-hangar-release-verify`) so its
  start-up imports are restricted too; a DLL planted beside it in the user-writable install
  folder is never loaded elevated.
- A mutation path on a drive letter must name a direct local volume. Checking
  `GetDriveTypeW` alone is insufficient: a `SUBST` letter can appear local while
  naming a folder inside the project under another spelling. Before opening or
  creating a source, backup destination or recovery folder, the mutation path
  gate also checks `QueryDosDeviceW` and refuses folder aliases or an unreadable
  device mapping. Existing local volume letters remain eligible.
- Every recovery or cleanup absence decision uses one direct-local tri-state
  observation: present with native identity, provably absent below a retained
  local ancestor chain, or ambiguous. UNC, WSL, device namespaces, alternate
  streams, mapped or aliased drives, reparses, cloud recall state and unreadable
  objects become ambiguous before a leaf probe; ambiguous never means deleted or
  safe to remove. Cleanup enumerates and removes only through the exact bound
  directory handle. Path spelling is exact when a case-sensitive directory is in
  the chain; an ordinary Windows case alias is accepted only when native volume
  and FileId prove the same object.
- **An object is never permanently deleted without a verified recovery copy that covers
  its complete supported representation, except through the Review & clean delete modes
  below, which the person chooses explicitly for one reviewed cleanup check .** This is enforced in the backend, not the UI.
  The migration-era `permanent_delete_entry` command is retained only as an explicit
  fail-closed compatibility symbol: action-only permanent-delete grants are deliberately
  impossible, so no production caller can reach its historical body. A
  `backup_manifest/1` cannot authorize a Recovery final deletion or a cross-volume move; its
  only deletion authority is Review & clean's "Back up, then delete", described below.
  Project/batch final removal requires an `object_archive/2` proof for the exact
  file/directory/topology group, including allowlisted streams and security metadata, plus
  a successful replay and recapture. The only allowlisted named stream is one download mark
  (`Zone.Identifier`, at most 64 KiB) on a file; every other named stream, a second mark or a
  larger one is refused by the archive and blocked before UAC. A marked file is released only
  when its final share-zero handle holds the mark deny-write and the mark is byte-for-byte the
  one recorded in its committed archive; the disposition guardian accepts that profile only
  when its authenticated bind allows it. A move into a recovery folder also refuses unless its applicable recovery
  proof covers every concrete plan object.
- Mutation acts only through a fresh Operation Plan: execution aborts if the target's
  `target_fingerprint` changed since the preview was built.
- Protected and sensitive files are excluded from recoverable-space figures. A complete
  folder-emptying operation may back up and move only those protected entries that are
  locally mutation-owned, inside the selected target, explicitly disclosed and confirmed;
  the verified backup must content-cover every such file. Shared/external protected entries
  remain ineligible and block the operation.
- Reparse points are never followed and their targets are never touched. A disclosed link
  object may become eligible only through the separately tested no-follow link profile that
  captures and round-trips its exact reparse payload. Until that profile is present, the link
  and any required ancestor directory remain held with a stable blocked reason; a regular
  file or directory can never be routed through a link-removal path. Backup and move refuse the
  whole reviewed list when it contains a link or a cloud-synced entry. The Review & clean
  delete modes keep each such entry in place instead : it is
  listed by path, never read, followed or deleted, and neither is what it points to; a file in
  the list that a link points to stays too; everything else in the list can be deleted. A link
  to the reviewed folder itself or above keeps the whole list, unless that hold is passed
  under the rules of "Passing a link hold" below (AI Connector only).
- Every destructive action is journaled before it runs. Batch/item intent, exact identity,
  archive proof (when the action has one) and disposition outcome have explicit states. A
  crash after physical deletion is reconciled from FileId/proof/absence evidence and commits
  the item, held-entry, operation and per-volume space effect coherently; recovery never
  automatically resumes an irreversible delete. If both the original and held copies exist
  after an interrupted cross-volume move, neither is deleted: the held copy is exposed in
  Recover. Genuinely ambiguous outcomes remain non-terminal and block conflicting mutation.
  Review & clean deletes and Recycle Bin sends have their own reconcilers. An item whose
  delete intent was never journaled is reported as not reached; the same FileId at the
  original path is kept; the FileId found at another path is reported as moved elsewhere,
  never as deleted; a FileId counts as deleted only when the natively measured not-found
  result (ERROR_INVALID_PARAMETER, 87, on Windows 11 26200 NTFS) comes from a lookup whose hint
  is proved to be on the recorded NTFS volume, and the original path is gone or names another
  object; for the Recycle Bin, a FileId named under the
  person's own `$Recycle.Bin` is in the Recycle Bin, and a file left with only its safety
  name is put back. Recycle Bin reconciliation never calls the Windows shell again. These
  actions are never resumed, never rolled back and never reported as undone, and the generic
  move rollback never interprets them.
- Recovered-space accounting is based on completed source removal, not on a successful copy.
  If a verified cross-volume held copy is created but the source unlink fails, the operation
  reports a failure, records zero recovered bytes and keeps the held entry recoverable.
- Final removal is visible whenever a mutation build has held objects; it is not governed by a
  persistent global enable switch. Availability never authorizes execution. The backend rebuilds
  an immutable project/batch preview, requires an object-complete `object_archive/2` proof for
  every eligible topology group, and consumes a short-lived OS-random confirmation bound to the
  exact preview digest and selected groups. Unsupported objects fail closed individually and stay
  held. The legacy one-entry command may retain its old migration-only setting temporarily, but it
  is not the product path and cannot authorize the new batch operation.
- **Delete from Review & clean .** Review & clean offers three
  ways to delete the objects of one reviewed cleanup check: *Back up, then delete*; *Send to
  the Recycle Bin*; *Delete permanently, no backup*. Only a person can use them: in the app, or
  by saying yes to both native questions an AI total control v2 delete request raises.
  Every mode:
  - rebuilds the Operation Plan and refuses on any change of `target_fingerprint`, mutation
    scope, link-check completeness or scan completeness;
  - acts only on concrete plan files whose volume, FileId, size, mtime and BLAKE3 were read
    from one no-follow handle when the list was reviewed, and re-verifies them under an
    exclusive no-follow handle immediately before acting; a file that changed, is in use or
    has more than one name stays in place and is reported. Modes (a) and (c) also keep a file
    on any drive other than NTFS (such as a ReFS Dev Drive), checked when the list is reviewed
    and again on the deleting handle, because Recovery could not settle an interrupted delete
    there;
  - never includes shared, external-hardlink, link or cloud-synced entries;
  - lists a folder the scan keeps as one item (node_modules, target, .venv, .git and the like;
    `hangar_protect::is_heavy_or_protected_container_path`) only when the person ticked it in
    the Delete dialog for this check . Both ticks are off
    by default and each check, backup and Second opinion about a link hold carries them
    explicitly: package, build and tool folders on one tick (the dialog names each folder, its
    measured size and the tool that usually rebuilds it), `.git` folders on their own tick
    under a warning that the history can't be rebuilt; a `.ssh` folder is never listed. A
    ticked folder is listed at check time without following anything (a link or cloud-synced
    entry inside it is kept and listed like any other, so the link hold below sees it; each
    folder inside is checked right before and right after it is listed to be still a plain
    folder with the same volume and FileId, so a folder swapped for a link meanwhile makes the
    ticked folder stay as one item), and
    every file inside is read through the same no-follow handle, identity, size, time and
    BLAKE3 as any other file of the list, with the same keep rules (in use, more than one
    name, named streams); private (`is_sensitive_path`) and `.ssh` files stay whatever is
    ticked, and a `.git` file stays unless the Git history is ticked. A ticked folder with a
    folder inside that has its own Git history (a `.git` folder or `.git` file anywhere in it,
    such as a project copied in by hand that may have changes saved nowhere else) stays whole,
    whatever is ticked, and the dialog says so. Settings written by hand that no tool rebuilds
    stay even when their folder is ticked: `.cargo/config.toml` and `.cargo/config`
    (`unlisted::is_hand_written_config`; add a name there only for a file a person writes). A shared
    cache other programs use (`.cache`, npm's and pip's caches, the pnpm store, Cargo's registry,
    uv's cache, Go's module cache, Ollama's models — `unlisted::is_inside_cache_folder`, the same
    marker list the dialog mirrors) has **its own tick**, off by default : unticked it stays whole and the dialog names it as the shared cache it is, and a
    file found inside a ticked folder under such a marker (`node_modules/.cache/...`) stays as
    shared; ticked, the folder is listed like any other ticked folder and its files are checked one
    by one, and the dialog says in the same breath that other programs use it and download those
    files again. The same marker list decides the folder and the files inside it, so the list shown
    and what ticking it lists cannot disagree. `.git` inside a cache path still needs the Git tick.
    A ticked
    folder that holds another project Code Hangar lists, or lies inside one (registered roots
    may nest), stays whole too, and the dialog says so: its files are that project's as well.
    Roots are compared as text and by folder identity (volume and FileId, a root that is itself a
    link resolved to the folder it names), so a root written through a junction still counts; a
    root at or above the project's own root, by text or identity, never keeps a folder whole.
    An unreadable, remote, WSL, cloud-only or otherwise unsafe registered root is opaque: it is
    never probed through a pathname and conservatively keeps a ticked folder whose separation
    cannot be proved. Only roots proven direct-local through their complete retained ancestor
    chain participate in a native-identity comparison.
    A file found this way that the check already lists, keeps or reports as shared (by path, or
    by volume and FileId) is never added again, and the delete preview never makes a path it
    keeps a candidate as well. A ticked folder Code Hangar can't read completely stays as one
    item and nothing in it is deleted. Every ticked folder is walked first, counting entries,
    files and sizes as each folder is read; above 500,000 files, 50 GB or 1,000,000 walked
    entries across the ticked folders (`unlisted::MAX_LISTED_FILES`, `MAX_LISTED_BYTES`,
    `MAX_WALKED_ENTRIES`) the check is refused in plain words
    naming the limit (`unlistedTooBig`) before any file is read, hashed or held, and the sizes
    read while checking are counted against the same 50 GB again. So is a listing whose files
    that could join the list, with the check's own, exceed what one delete takes
    (`REVIEW_DELETE_MAX_OBJECTS`), once listed and before any file is read. Memory holds each
    file's path, size, identity and hash, never its contents. Listing and reading run without
    Code Hangar's list open and with the file-action lock held only for reading (a scan can
    run and save meanwhile; no backup, move or delete can start): the plan and its own files
    are read first with the lock held for writing, then the ticked folders are listed, each
    file is read and the reviewed list is made (every file read again), and only then, with
    the lock held for writing again, the plan must still match and the other projects' roots
    must be unchanged before the list is held; otherwise it is refused as out of date. Each
    step reports progress like a backup (`mutation_progress_status`: listing, checking,
    rechecking) and Stop (`mutation_cancel_current`) ends the check at the next entry or file
    with the answer `stopped`: nothing it gathered is held, and nothing is deleted. Confirm and
    start still re-check the plan and the kept links, and the engine still re-verifies each
    file's identity and BLAKE3 under an exclusive handle right before deleting it. The dialog
    reports every file found and the ones that can be deleted apart, and says each one was
    checked only when the check read every file (the counts
    before *Back up, then delete* makes its backup say they are checked before anything is
    deleted); that backup's folder check counts the ticked folders' files in the space needed
    and in the same-drive question. Only the backup of *Back up, then delete* accepts the ticks (the same ones, so it
    covers the same files); every other backup and every move refuses them and never lists
    inside such a folder. That backup lists and reads the ticked folders the same way before
    it copies anything: the lock held only for reading, Code Hangar's list closed, the same
    limits, progress and Stop; then, with the lock held for writing again, the plan and the
    other projects' roots must still match. A Stop there copies nothing and records nothing
    ("You stopped the backup before anything was copied."), and so does a Stop while the
    backup engine reads every source once more before its first copy (reported as the
    backup, 0 files done; `BackupError::StoppedBeforeCopying`). Nothing listed this way is
    written to the inventory;
  - reads every candidate's name again when the list is made, however the file was found
    (Code Hangar's list or a ticked folder listed now): a file private by its name now
    (`is_sensitive_path`: `.env.local`, `.npmrc`, `id_ed25519`, `production.env` and the like)
    or under `.ssh` stays, reported as private or protected, whatever its scan recorded, so a
    list scanned before a name became private never offers it; the backup of *Back up, then
    delete* never copies such a file either (`delete_flow::kept_by_name`);
  - keeps every link (junction, symbolic link or other reparse point) and every cloud-synced
    entry of the reviewed list in place instead of refusing the whole list : each one is listed by its exact path in the Delete dialog and journaled as
    kept; it is never read, followed or deleted, and neither is what it points to. Where each
    kept link points is read from its own reparse data (`FSCTL_GET_REPARSE_POINT` on a handle
    opened with `FILE_FLAG_OPEN_REPARSE_POINT`, never following it; junctions, absolute and
    relative symbolic links and WSL links, through chains of links), and every file at or below
    a target inside the reviewed folder stays as "a link points here", listed by path; a target
    at or above the reviewed folder keeps every file of the list (a "link hold"; the dialog
    explains it in plain words, names each such link and where it points, and never asks the
    person to remove a link by hand). A link whose target can't be
    read (or whose way to its target passes a folder that can't be read, anything but "not
    found") is reported, and every file in the reviewed folder stays, because its real target
    could be any of them. A target outside the reviewed folder is never touched: only reviewed
    files are ever deleted. The checked list keeps a fingerprint of what its kept links keep
    (every target, whole-list hold and unreadable link, read at check time); confirm and start
    read every kept link again, with or without a hold, and refuse ("Press Check again",
    nothing deleted, the grant unused) when a link now points somewhere else or reads
    differently.
    **Passing a link hold (AI Connector only).** The whole-list hold of readable links pointing
    to the reviewed folder or above may be passed only after an explicit local human decision.
    The person reviews the warning, ticks "I understand" and presses the local check-again
    button. That action is independent of Second opinion: its Yes, No or Check this yourself
    remains visible advice, never enables the button and never satisfies a backend mutation
    precondition. The backend (`delete_flow.rs`, `link_hold.rs`) records the local approval in a
    separate in-memory store reached only by the local delete-check command path. Mutation code
    never reads the advisory model-answer store.

    The local approval is bound to the target node, its `target_fingerprint`, the way to delete,
    which folders kept as one item were ticked (an approval for the list without them never
    passes the list with them, and the other way round), a BLAKE3 subject of the reviewed folder
    and every holding link with its resolved target, and a BLAKE3 digest of every file of the
    list by path with its size and last change, whatever keeps it (adversarial review of
    2026-09-26: files added inside a ticked folder changed neither the target's fingerprint nor
    the links, so an approval for 5 files must not pass a list of 6). The check and a backup's
    claim gather the list again; confirm and start take the checked list's files to delete as the
    check read them (its digest binds them, and the engine reads each again) and read every file
    that stays again from its own metadata, never followed. Each uses the local approval only for
    exactly the list it was about; otherwise it refuses as having no recent local approval for
    this exact list, and nothing is deleted or backed up.

    The checked list keeps that subject; confirm and start read the list's kept links again
    (without following them) and go on only when they give exactly that subject and the approval
    is about it too, otherwise the whole list stays and nothing is deleted (a junction retargeted
    after the check is refused). Any other readable link of the list whose target lies outside
    the project (read from its own data and placed through every link on the way, never followed;
    owner direction of 2026-09-26) is kept like every link, and the approval keeps it too, with
    what it names: the check, confirm, a backup's claim and start use the approval only while each
    such link still names exactly that and still points outside the project, otherwise nothing is
    deleted or backed up. A link that appears in a ticked folder after the approval is kept like
    every link, but the approval doesn't list it.

    The local approval is valid for 5 minutes and is taken once by the delete it allows (checked
    again at confirm and taken at start; without it nothing is deleted). *Back up, then delete*
    claims the approval when its backup starts (purpose `deletePastLinkHold`, the links read again
    and bound the same way; no local approval, nothing is backed up), so a long backup can't expire
    it; a finished backup binds it to that backup id for 5 minutes, a failed or stopped one puts it
    back as it was, and the delete step accepts it only with that exact backup. The operation's own
    record (`plan_json`) then carries `linkHoldPass` (links kept, the local decision identity and
    time, in wire-compatible fields), and Recovery › Past actions says so in the AI Connector
    ("1 link kept; deleted after your local link-hold approval"). Other records are written unchanged. A list
    with any link Code Hangar couldn't read is never passed; a list whose links, targets or
    files changed gets a new subject and is refused. Passing lifts only that whole-list hold:
    the links themselves stay (journaled as kept, never read, followed or deleted), a target
    strictly inside the reviewed folder still keeps what it holds, and every other rule of this
    section applies unchanged. The person still ticks "I understand" before the check past the
    hold; only that local button gesture issues a one-shot approval. Ordinary, automatic and
    post-backup rechecks can use an existing approval but cannot issue or renew one. The person
    then confirms the delete as usual (count, tick, grant). Code Hangar without the AI Connector has none of
    this: it records neither answer nor approval, and its backend refuses any request to pass a hold.
    A file at or below a kept link (a stale record reached through it) stays too, without being
    opened, and a folder holding a kept entry is never removed. Every identity, hash and ancestor check
    above still applies to the files that are deleted, so a folder swapped for a link after the
    review makes its files stay;
  - consumes a short-lived, single-use, OS-random grant scoped to that reviewed list's digest,
    the mode and the exact count shown to the person;
  - journals the operation and every item before the first side effect, and each item's
    delete intent before its disposition;
  - never invokes the elevated helper and never creates a recovery-folder entry;
  - lets Stop take effect between items, and removes a folder only when it is empty, never
    above the reviewed target and never through a link;
  - reports freed space per drive from completed removals only, and never claims a recovery
    copy that doesn't exist.

  (a) *Back up, then delete* deletes a file only when the verified `backup_manifest/1` backup
  named for this delete (in the app, the one the dialog just made) content-covers it (same
  source stamp and BLAKE3). Any verified backup that covers the file this way is accepted; the
  check doesn't require that it was made after this cleanup check. The backup copy is held
  bound by handle while the file is deleted. That backup keeps contents, names, folders and
  the download mark (`Zone.Identifier`, at most 64 KiB, written to the copy byte for byte and
  read back, so a downloaded file's copy is still treated as downloaded; a backup drive that
  can't hold named streams, such as FAT or exFAT, gets the contents only), not Windows
  permissions, timestamps or any other named stream, so a file carrying a named stream other
  than the download mark stays in place. Code Hangar deletes
  that backup only when you delete it in Recovery (*Delete a backup*, below).

  (b) *Send to the Recycle Bin* is not a deletion by Code Hangar. It runs as the signed-in
  user and is refused while the process token is elevated (checked, `TokenElevation`), one
  item per `IFileOperation` call whose progress sink cancels the call whenever Windows
  announces a delete that would not go to the Recycle Bin (no `TSF_DELETE_RECYCLE_IF_POSSIBLE`).
  It is offered only on a fixed local NTFS drive whose Recycle Bin is on and whose size limit
  Code Hangar can read, only for items and batches that fit within that limit without Windows
  emptying older items (sizes counted in the larger of 4 KiB and the drive's cluster size, and
  the fit checked again against a fresh reading right before every item), only for paths the
  shell addresses exactly (no trailing dot or space, device name or `/`; the drive-form path
  must round-trip `GetFullPathNameW`) and only when every name the files would get inside
  the Recycle Bin fits the path limit. Items too big for the Recycle Bin are refused, never
  deleted outright; everything refused stays in the project and is never handed to Windows.
  A folder is listed again right before its call; after it was sent, anything in its Recycle
  Bin folder that was not a reviewed file stops the send and is reported. Before each call
  every file of the item gets a journaled second name (a hard link) in a Code Hangar-owned
  folder on the same drive; the journal row naming it is committed before the name or its
  folder exists. An item counts as sent only when each of its files has a name under the
  person's own `$Recycle.Bin` that is not delete-pending. If Windows deleted instead, Code
  Hangar puts the files back from those names, reports it and stops. The extra names of sent
  files are kept until the whole batch has run, then each file is proved in the Recycle Bin
  again (or put back) before its extra name is removed, and an extra name is removed only while
  the file's other name opens to the same FileId and is not delete-pending. A send that can't
  be settled keeps file actions paused until the person chooses: put files back, remove the
  extra names that are not a file's last name, or keep them as the person's copies (Recovery's
  interrupted-action card offers exactly these three choices, and each checks again first). Folders
  the send left empty are removed outright (they hold no file). Sent items never become
  recovery-folder entries, and no space is reported freed until the Recycle Bin is emptied.
  A name Windows would read as a different file stays with its own reason, never as a path too
  long; an item the Recycle Bin could only take by emptying older items stays with its own reason
  and stops the send. Anything else Windows sent with a folder is reported in the result, not
  only in the journal. This mode is switched on in code (`RECYCLE_MODE_READY`); setting it to false
  hides it again and makes its executor refuse before any write.

  (c) *Delete permanently, no backup* creates no copy of any kind. The backend requires the
  dialog's explicit acknowledgement and a shown count equal to the reviewed count. Each file
  is disposed through its exact share-zero handle after a journaled delete intent (the
  read-only attribute is ignored on that handle only), with its link count and delete-pending
  state checked on that handle before the handle is closed.
- **Delete a backup (Recovery).** A backup stays until the person
  deletes it with Recovery › Backups › *Delete backup…*. Only a person in the app can use it.
  - A read-only check comes first. It shows the backup's folder, size and file count, and,
    computed from the journal, how many files deleted by *Back up, then delete*, deleted by *Delete
    permanently, no backup* with a recorded matching BLAKE3, or moved to a recovery folder and
    later deleted permanently, have this backup as their only verified copy, per
    folder they were deleted from. A file counts as having another copy only when another
    checked backup lists the same path with the same BLAKE3 and that copy, read in full now
    through a no-follow handle, is still the recorded file (identity) with that BLAKE3; the
    delete holds those copies and their verified manifests open until it is done, so none can
    be replaced or removed while they count; a
    safety archive kept by permanent delete doesn't count, because Code Hangar can't put a file
    back from one. When the backup's folder can't be found (moved or renamed outside Code
    Hangar), the dialog says "Code Hangar can't find this folder" and every deleted file the
    journal records against the backup still counts, so the acknowledgement is still required. When the backup is the only copy of any deleted file, the dialog says so
    ("This backup is the only copy of N files you deleted from …") and the backend refuses the
    delete without the "I understand" acknowledgement.
  - The delete consumes a fresh one-use permission, holds the file-action lock, refuses while
    an earlier action is unfinished, and runs only when a digest of the facts shown still
    matches the facts recomputed at that moment.
  - It is refused, with the reason, while any file in a recovery folder still points at the
    backup (a held file needs it to be restored or deleted permanently), while the backup holds
    previous versions of edited files, while an action that uses it is unfinished, or while its
    list of files is missing or unreadable and its folder still exists.
  - The backup is marked unusable (`verified = 0`) and the start is recorded before the first
    file is touched. Only the files its manifest records are deleted, each only when its path
    lies strictly inside the backup folder, each through one no-follow handle with every
    ancestor held, checked against the identity the manifest recorded and its BLAKE3, and
    deleted through that same handle. Nothing else in the folder is deleted, and no link is ever
    followed. A copy that changed, is in use or can't be proved stays and is reported. The list
    of files is deleted last, only when every listed copy is gone and only if it is still the
    list that was read. Folders are removed only when empty, deepest first, never above the
    backup folder. A `backup_delete` operation (never pending) records every file's outcome; an
    interrupted delete is finished by running it again, and when it was interrupted after its
    list of files went, the retry removes the empty folders left in the backup folder, deepest
    first, each through its exact handle. A retry records the larger only-copy count and never
    clears an earlier acknowledgement.
- **Restore all keeps case-sensitive project scopes separate.** The renderer first
  groups by exact component spelling and may use a folded spelling only when it has
  one unique candidate. The backend remains authoritative: it binds the requested
  root and each candidate root by native identity, accepts an ordinary Windows case
  alias only when those identities match, and never includes a distinct `Foo`/`foo`
  sibling. Each listed file still goes through the ordinary one-file restore proof;
  a group match by itself grants no write authority.
- Irreversible grants exist only scoped to a server-built preview digest, an exact count and a
  kind: `PermanentDelete` for Recovery; `DeleteAfterBackup`, `SendToRecycleBin` and
  `DeleteWithoutBackup` for Review & clean. A grant of one kind never authorizes another, and
  the action-only token command can issue none of them.
- The verified-backup destination folder (scratch root) is authorized by identity only: a held,
  no-delete-share directory handle on NTFS, on the archive's volume, with the same volume serial
  and file index as the folder bound. Its modified time and size are not part of the
  authorization (the bound stamp and the capability stamp carry neither), because the pipeline
  itself writes into that folder.
- See `docs/gates/gate3_mutation_hardening.md` for the full checklist and the mandatory
  local release gate (`scripts/local-ci.ps1`).

## Reversible removal from AI apps (mutation feature)

"Remove project everywhere" un-registers a project from the AI apps that track it
(`crates/hangar-api/src/app_removal.rs`). It never touches the project's own files on disk;
it only edits the apps' OWN registries, and every change is recorded before it is made so it
is always reversible (the in-session Undo and the durable `removals.json` manifest behind the
Recover view).

- **Surgical edits to SHARED configs never clobber a concurrently-running app.** Cursor
  `storage.json`, Claude `~/.claude.json` and Codex `config.toml` are opened once without
  write/delete sharing, must be regular single-link files, and are re-read and compared through
  that same handle before an in-place write, sync and readback. Before the write, the durable
  removal journal holds the complete verified pre-image, content hash and file identity. An
  ordinary failure rolls back through the held handle; a process/power interruption leaves a
  Recovery record able to restore torn or malformed bytes while preserving a third-party
  conflict. The same identity-bound rule guards restore.
- **Removing one project never silently de-registers another.** An Antigravity per-project
  file can bundle several folder roots; if it lists siblings, only the target's
  `projectResources.resources[]` entries are surgically removed (a `json_array_item` record,
  restore re-appends exactly them). Cursor/Codex/Claude removals use exact path spelling, or
  a currently-proven native filesystem identity for an ordinary Windows case alias, and edit
  only that project's key/table. Missing case-only aliases fail closed. A blank project root
  is refused before it can match degenerate empty entries.
- **Whole-directory Recovery is private before the move.** Before a Cursor workspace folder
  is renamed into Recovery, Code Hangar enumerates and identity-pins its complete direct-local
  tree without reparses or hardlinked files, stores each relative UTF-16 path, type, identity
  and exact DACL/protected bit in the private durable journal, and applies a protected
  current-user/SYSTEM/Administrators DACL through every held handle while the tree is still at
  the app's path. It verifies the complete private tree before and after the same-volume root
  rename. Recovery moves the still-private identity-bound tree back first, then restores every
  saved DACL through held handles in parent-before-child order with exact readback. A prepared
  or partially-private pre-move crash is repaired in place; any missing, added, replaced or
  reparse object keeps the record and fails closed. Windows cannot revoke access already
  granted to a handle another process opened before privatization; the protocol prevents new
  opens and detects identity/tree changes, but that operating-system limitation remains.
- **A partial failure is never silently unrecoverable.** Each app runs independently
  (best-effort); a failure in one is a warning, not an abort, and every change actually made
  on disk is persisted to `removals.json` before the warning is surfaced — so the Recover view
  can always reverse it.
- **Restore is idempotent and non-clobbering.** Hermes `db_rows` re-insert with
  `INSERT OR IGNORE`; a `file`/`dir` restore skips an original the app has re-created;
  progress is persisted so a retry never double-applies.
- **Containment.** A restore only writes under a managed registry location (the user config
  roots, with the dotted-segment escape hatch anchored to WSL UNC paths), never follows a
  reparse point, and keeps `file`/`dir` backups strictly inside the managed backup folder.

## Local retrospective review evidence

The What changed/Recap surface is read-only and retrospective. It combines only
bounded evidence already present on the machine: supported local AI-session edit
records, the local Git object database/index/working tree, the current authorized
project file, and normalized entries previously retained in the encrypted catalog.

- Git is invoked directly as `git` without a shell, with `--no-ext-diff`,
  `--no-textconv`, `--no-pager`, bounded output and an eight-second timeout. Each
  command disables `core.fsmonitor`, points `core.hooksPath` at `/dev/null`, disables
  system/global Git configuration and removes inherited Git/diff configuration
  variables. A runtime allowlist refuses every subcommand except local `diff`,
  `status`, and `rev-parse`; no fetch, pull, push, clone, remote, hook, credential,
  commit, branch, checkout, reset or restore command can pass through the production
  Git runner.
- A reviewed Git baseline is a validated full 40- or 64-hex-character local object
  id. It is passed as a single process argument, never interpolated into a shell.
- Current-file comparison canonicalizes existing targets, refuses reparse points,
  and proves the canonical target remains inside the registered project before a
  body is read. Sensitive/Protected files, non-UTF-8 files and files above the
  bounded read limit are labelled unverified instead of being opened.
- Review-ledger payloads are secret-redacted before storage. Sensitive paths,
  Protected Zones and paths that cannot be proven inside the project are removed
  from the persisted copy. The ledger is in the SQLCipher catalog, has per-entry
  and per-project retention caps, and never stores an unredacted session body.
  Each entry carries a Blake3 content hash, the preceding retained entry hash and
  its own chained entry hash. Reads validate payload and chain integrity and omit
  tampered entries instead of treating them as evidence. Ledger rows are evidence,
  not session-body cache entries, and remain governed by their own bounded retention.
- Cursor reconstruction reads only the selected composer's ordered local records
  and only accepts `edit_file_v2` bubbles with a persisted precomputed diff. Missing
  line numbers remain missing; prose and unsupported tool activity are never
  converted into invented edits.

## Outbound AI Assist (connector edition only, opt-in)

The optional AI Assist layer is the app's only built-in outbound client. It is
compiled solely into Code Hangar AI Connector (`hangar-api/online_ai`) and is
invisible and physically absent from the strict `core` lane, Code Hangar without the
AI Connector, and the
separate stdio MCP connector. The provider is **never hardcoded**: the user chooses it —
Off, a local model server, or their own API endpoint.

- The only network crate is `reqwest`, declared only in `crates/hangar-ai/Cargo.toml`.
  `scripts/check-no-outbound-deps.mjs` allows that single manifest exemption and proves via
  `cargo tree --features core` that neither `reqwest` nor `hangar-ai` is in the base graph;
  `hangar-ai` is also in `forbiddenBasePackages`. The same guard resolves
  `cargo tree --locked --offline -p code-hangar-mcp` and refuses `hangar-ai`, HTTP/DNS
  clients, and transport/TLS packages anywhere in the stdio connector tree. On Windows
  reqwest uses the OS TLS stack (SChannel); no OpenSSL.
- Frontend editions are also compile-time separate. `tauri.conf.json` always invokes
  `build:local` (Vite mode `offline`), while `tauri.connector.conf.json` invokes
  `build:connector`. `scripts/check-frontend-edition.mjs` fails packaging if Code Hangar
  without the AI Connector contains AI Connector chunks, provider endpoints, AI/MCP command
  names or AI Connector-only UI copy, and requires those capability assets in Code Hangar AI
  Connector. The runtime `activeFeatures` check is defense in depth, not the mechanism that
  keeps dormant AI Connector code out of Code Hangar without the AI Connector.
- **Provider-agnostic, default Off.** The provider is configured in the encrypted settings
  store: General AI's three options side by side (local AI model on your PC, online service, Codex
  app), each with its own saved details, and which one is active (`crates/hangar-db` record
  `general_ai_options_v1`, default `off`). Only the active option
  is ever resolved or contacted; the others are stored details. The active option is also
  written to the keys `ai_provider_mode|base_url|model|format` an earlier build reads; a
  database without the record loads that single option losslessly as its option and keeps it
  active, and when an earlier build changed those keys afterwards, that newer choice wins for
  its option. Switching the active option (one click, `ai_general_option_use`) re-checks the
  saved details by the same rules as a save and never changes another option's details or the
  key. `off` means nothing is ever contacted — `hangar-api::resolve_ai_provider_config`
  hard-errors before any request is built, so a fresh install makes zero outbound calls until
  the user explicitly configures a provider. No provider/endpoint is baked in as a default;
  the UI presets (example local servers and API providers) are quick-fill **data**,
  not stored defaults.
- **Local mode is loopback-enforced.** A `local` provider's endpoint must resolve to loopback
  (127.0.0.0/8, `::1`, or the `localhost` domain). The check parses the URL with the **same
  `url` crate reqwest uses**, so the host validated is byte-for-byte the host reqwest will dial —
  closing parser-divergence bypasses (e.g. WHATWG treats `\` as `/`, so `http://evil.com\@localhost`
  actually dials `evil.com`). It runs at persist time (`ai_provider_set` refuses to store a
  non-loopback local URL) and again at send time against the **exact request URL** inside each
  adapter in `hangar-ai`. Local mode is keyless — any saved key is ignored so a cloud key can
  never leak to a local server.
- **Discovery is explicit and finite.** Nothing probes on mount or at startup. "Find local
  models" checks only the fixed numeric endpoints `127.0.0.1:11434`, `:1234`, `:8000` and
  `:8080`, sequentially, with a two-second timeout, no proxy and the same final-URL loopback
  guard. It performs no DNS, LAN scan or registry/process inspection. A discovered server is
  returned as a draft and is not persisted until the user chooses it and presses Save.
- The provider API key (used only in `api` mode) lives only in the Windows Credential Manager
  (via `keyring`). Its storage and origin binding live in the network-free
  `hangar-credentials` crate; `hangar-ai` reads it only when constructing an approved desktop
  provider request. It never crosses the IPC boundary to the webview, the app database, or
  logs. It is sent only as the provider's auth header
  (`Authorization: Bearer …` for the Chat Completions format, `x-api-key` for the Messages-API format).
- Every Code Hangar vault read/write/delete takes one in-process lock and, in production, one
  named Windows mutex shared by the desktop and local stdio sidecar for that logon session.
  Fingerprint comparison, destination write, readback and cleanup therefore exclude another
  cooperating Code Hangar process. Windows Credential Manager exposes no conditional delete;
  an arbitrary external process running as the same user does not honor this mutex, so externally
  owned import slots are preserved and mismatches fail closed instead of being silently removed.
- **The online key is bound to its origin and survives switching.** General AI's key is stored
  with the origin (scheme, host and port, parsed with the `url` crate) of the online service
  address it was saved for, and `hangar-ai::resolve_key` returns it only for a request to exactly
  that origin: another path on the same origin receives it, another scheme, host or port never
  does, and a local server never does. It stays saved while the local AI model on your PC or the Codex
  app is active and is used again, untyped, when the person switches back. Saving an online
  address with another origin neither clears nor moves the key: it is simply not sent there,
  and Settings says so, until the person types that service's key or confirms twice that the
  saved key is for it (`ai_key_use_for_online`, refused if the saved address changed from the
  one shown). A key saved by an earlier build recorded no origin: it is bound to the online
  service's origin on the first read after the upgrade only when that service was the active
  option (where it was being sent); otherwise it is sent nowhere until the person confirms or
  types it again. It stays removable in every case.
- **The application-owned key buffer is zeroized on every request path.** A key read from the
  vault remains a `vault::Secret` (`Zeroizing<String>`) through explain, streaming, provider test
  and model-list probes, and is dropped as soon as that operation finishes. Request construction
  borrows the secret; it does not create another application-owned plain `String` copy.
- **Tests never touch the real Windows Credential Manager.** Every read, write and delete of a
  saved key, in every crate, goes through `hangar_credentials::vault` (re-exported by
  `hangar_ai::vault` for compatibility; a test fails if any other source file uses the
  credential store). The credential crate's unit tests use a per-thread in-memory vault.
  Dependent test executables link a development fixture that selects the same backend
  before any test thread starts, including in the release profile. Debug-built subprocesses
  also support `CODE_HANGAR_FAKE_VAULT=1`. Packaged executables exclude this fixture.
  hangar-ai, hangar-api,
  hangar-mcp, the desktop app and the MCP server each have a guard test that fails the run if
  their test program would reach the real vault, so running the tests never reads, replaces or
  deletes the owner's keys (service `code-hangar` or `code-hangar-import/...`).
- **Codex OAuth is a separate general-provider transport.** `codex` mode requires
  `codex_oauth` format and an explicit existing absolute local executable path.
  That selected installation is a trust boundary. It is spawned directly without
  a shell, in an empty temporary directory, and authenticates through its own
  ChatGPT login. Code Hangar neither extracts nor stores OAuth tokens and never
  substitutes the API-key gateway. Disclosures identify OpenAI; custom overrides
  of the OpenAI provider are rejected. Inherited configured MCP/apps/plugins and
  execution tools are disabled for the ephemeral explanation. Ambiguous override
  names, unexpected server requests and non-explanation completed items fail.
  The transport is bounded to one request, 120 seconds, 2 MiB frames/output and
  16 MiB aggregate events. Cancellation stops the owned child; transmitted data
  cannot be recalled. Provider behavior is not equivalent to the offline guarantees of
  Code Hangar without the AI Connector, and rejection of unexpected items is defense in depth, not a claim
  that arbitrary third-party executable behavior is contained. User-facing
  technical details redact environment roots, absolute paths, credential-shaped
  values and private-key material before crossing into the webview; copying those
  details requires the person's explicit action in the UI.
- Every send runs a hard send-gate first (`crates/hangar-api/src/ai_assist.rs`), unchanged and
  provider-independent: a file with a sensitive path (`.env`, `.pem`, `.ssh`/`.aws`/`.gnupg`,
  key/credential files) or content that matches a secret pattern is refused before any byte
  leaves the machine. The patterns cover private-key blocks; the provider token families a
  working developer folder carries (AWS, GitHub including app and OAuth tokens, GitLab, npm,
  Stripe, Slack, Google, Hugging Face, Groq, xAI, DigitalOcean and the `sk-` families);
  connection strings that embed a password; hard-coded `Authorization` headers; signed tokens
  (JWT); and a long value assigned to a credential-shaped name, which is what covers the
  providers nobody enumerated. Names are matched as words across `_`, `-` and camelCase, so
  `AZURE_OPENAI_KEY` counts and `monkeyPatch` does not, and a bare word like `key` counts only
  as the name something is ASSIGNED to — the gate refuses a whole file rather than redacting it,
  so an over-eager rule costs the reader the feature. Both directions are pinned by test. The
  gate is re-run server-side on the actual send, never trusting the preview, so a misconfigured
  external provider can never receive secret-bearing content.
- **The literal request disclosure uses the real request builders.** Rust freshly resolves the
  inventory node/provider and re-runs the same file/selection and secret gates used by the send,
  then returns the exact final URL and compact JSON body. Authentication headers are never part
  of that value. Local mode also discloses the possible `stream: false` fallback body; changing
  target, lens, level or model clears the previous disclosure in the webview.
- **Streaming cannot create a paid retry.** SSE is used only for loopback providers. A local
  server that explicitly rejects streaming or returns no readable deltas may receive one
  disclosed non-streaming retry. External API mode always makes exactly one complete-response
  request and emits the result as one UI delta. Every response reader is capped at 2 MiB at the
  underlying byte stream, and the UI preserves any partial text if a stream then fails.
- **Provider redirects are never followed.** Every AI HTTP client uses
  `redirect::Policy::none()`. A 3xx response is returned as an error and cannot replay a body or
  credential to a different origin; regression tests cover 307 and 308 redirects to non-loopback
  targets.
- Provider-facing AI commands are read-only: they never route into plan-build/execute/mutation.
  The optional selected-passage suggestion returns an opaque, in-memory proposal only; a separate
  explicit local command applies it after confirmation under the light-correction rules below.
- Every UI entry point (the "Explain this code" menu item, the provider settings card) is
  gated on `activeFeatures` including `agent_automation` — not rendered at all otherwise.

### AI session usage and soft cap

Every call that can reach a model passes through `hangar-ai::explain`,
`hangar-ai::explain_stream` or `hangar-ai::provider_test`. Those three functions update one
process-local usage store after success or failure, including partial streamed output. UI
previews, exact-request disclosure, local discovery and model listing do not infer and are not
counted as model calls.

- The meter retains only session start time, call count and estimated input/output token totals.
  It never stores a prompt, response, path, model output or request body.
- Input and output counts are provider-agnostic estimates based on bounded character counts; they
  are not a provider bill. Code Hangar does not invent a currency or price because model prices
  and tokenizers differ. Local calls are labelled as having no per-token API charge.
- The default 50,000-token cap is a warning threshold, configurable from 10,000 to 250,000 tokens
  or disabled. It projects the next bounded output allowance before a send but never blocks the
  user's explicit choice to continue.
- Reset clears only the in-memory process-session counters. Closing the app also clears them; no
  usage history is written to the encrypted catalog, browser storage or logs.
- Output allowances remain modest and command-specific. The usage warning cannot raise an output
  limit, trigger a retry or bypass the exact-request/secret gates.
- Second opinion sends are audited under `decision_provider`. A send to Jev (at TypeSafe, at
  OpenRouter or at another address) does not pass through these functions and is not counted in
  this meter. A second opinion answered by General AI goes through `hangar-ai::explain`, so it
  is counted like any other call to that AI.

### Optional guided learning

The reading aids that only Code Hangar AI Connector has remain subordinate to Explain and are closed by
default. They add no execution or project-write path.

- Walkthrough section ids, line ranges and hashes are reconstructed from freshly
  authorized bytes in Rust. The complete language-aware map may cover a file up to
  2 MiB, but every selected provider batch and its framing remains below 60 KiB;
  stale or invented section ids are refused before a send.
- Follow-up conversations are scoped to one inventory node and one reconstructed
  section, live only in process memory, allow at most three completed/reserved
  turns, and refuse concurrent turns. The usage preview includes the bounded prior
  turns; the real send re-resolves the node, section and secret gate again.
- Personal glossary persistence is off by default. The webview can submit only a
  term name; Rust resolves it against the built-in seed dictionary. The encrypted
  catalog stores only canonical term, definition and count (plus timestamps),
  never model output, code, snippets or paths.
- Anchored notes are local-only. Rust accepts an exact unique selection only on a
  complete, non-revealed, non-sensitive preview, derives the UTF-16 djb2
  `hashSnippet` anchor itself, and stores the note plus selection in the encrypted
  catalog. Listing re-anchors against fresh authorized bytes and labels an anchor
  `current`, `moved`, `ambiguous` or `stale`; the selection is never sent to a
  provider by the annotation commands.

### Reviewed one-file correction

Manual text changes and recognised-value changes are local correction surfaces, not an IDE or a
Git client.

- Project-file changes start locked on every app run and whenever the selected project changes.
  Unlocking requires an explicit acknowledgement and the exact project name. The unlock only
  exposes the correction controls for that project and never changes a file by itself. Opening a
  project, file, session, Recap or Git explanation does not unlock or enter a write path.
- The UI lock is an additional human-safety barrier, not an authorization boundary. Every write
  remains independently protected by backend project/path authorization, fresh-byte comparison,
  exact reviewed-output hash, verified off-project snapshot and atomic replacement. A frontend
  defect therefore cannot turn project navigation into a write or bypass the backend checks.
- A previously approved controlled project check still requires a fresh, unchecked confirmation
  for every run, with the exact detected command visible. Its warning states that project-code side
  effects outside the checked file may not be reversible. Deleting encrypted local comments or
  anchored notes also requires a separate permanent-delete acknowledgement.
- The backend freshly re-authorizes and reads the complete inventory file before producing a
  bounded line diff. A review is tied to the blake3 hash of the exact proposed bytes; applying a
  different draft is refused. The final write re-reads the file and refuses stale on-disk bytes.
- JSON and TOML must parse completely. Supported source files receive a deliberately lightweight
  local quote/comment/bracket check, clearly labelled as not a compiler; introducing a new detected
  structure error is blocked. Unsupported text formats carry an explicit warning instead of a
  false validity claim.
- Git context is passive evidence from the already local repository/index/working tree. It follows
  the read-only Git restrictions above and exposes no stage, commit, branch, revert, fetch, push or
  arbitrary command action. Other changed files are counted but never touched.
- Before every accepted write, Rust creates and verifies an off-project snapshot and then replaces
  the one file atomically. A file with more than one name (a hard link) is instead written in place
  through a verified handle, so every name sees the change; a failed in-place write is put back
  through the same handle or left with its previous version for Restore, and Restore can put that
  version back even over bytes the torn write left unreadable (they are kept as a version first).
  When the number of names can't be read, the save is refused. A save that fails before the file is
  replaced leaves no previous-version record behind (if its saved copy can't be removed, the record
  stays so the copy is still listed), and a file marked read-only is refused before anything is
  recorded. The download mark (Zone.Identifier, at most 64 KiB) is kept on the replaced file; a
  file with any other named stream is refused before anything is recorded. Previous versions are
  compared against freshly authorized current bytes through the same bounded diff before Restore
  becomes available; Restore snapshots the current version first, so it is itself reversible.
  Apply, Restore and Undo require a separate explicit confirmation after the relevant comparison;
  destructive confirmation controls are unchecked by default.
- Previous versions of project files have no limit, per file or in total : a save never deletes an older version. Past 20 versions of one file, the file's
  list and Settings suggest cleaning up. Settings › Project folders shows their count and space
  and deletes only what the person chooses (older than an age, or every version of one project),
  after a confirmation. That clean-up removes Code Hangar's own saved copies (plain folders
  directly inside `edit-snapshots`) and their records, and nothing else: never a project file,
  never a version still being saved or left by an interrupted save (`prepared`), never a saved
  copy another record uses. It is refused while a save or restore runs and while a start over
  waits, rechecks each version in its own write transaction, and is recorded in
  `edit_snapshot_cleanup`.
- The desktop text-write IPC accepts only a reviewed manual apply or a whole-file-CAS immediate
  undo. Recognised values are also bound to the reviewed proposed-file hash. Protected, sensitive,
  revealed, truncated, non-UTF-8, oversized, reparse and out-of-project targets remain refused;
  a file that belongs only to a temporary look is out of project.
- Large diffs have a fixed local output bound and disclose truncation. A truncated review never
  weakens whole-file CAS, validation, snapshot verification or the atomic write.

### Selected-passage correction

Code Hangar AI Connector may ask the configured provider for a replacement for one explicit text
selection. This is retrospective light correction, not an implementation agent.

- Whole-file and multi-file rewrite commands do not exist. The complete source must be at most
  60 KiB and is freshly read and hard-gated before the provider receives only the selected bytes.
- The selection must occur exactly once. Duplicate or stale anchors are refused rather than
  choosing the first match.
- Provider output is staged in a bounded, expiring in-memory proposal store. It cannot write a
  path, byte range or replacement supplied by the webview.
- After the user reviews a plain-language summary and the exact before/after passage, a separate
  local command re-reads the file, verifies whole-file blake3 CAS, re-checks the unique span,
  splices by byte in Rust, and runs the format/source validity guard.
- Every accepted suggestion first creates and verifies the same durable off-project snapshot used
  by manual/value edits. It is recorded as `ai_suggestion` with a `session_id`; undo restores the
  snapshot from before that session's first edit through the verified restore path.

### Controlled correction checks

Correction validation has two deliberately separate tiers. Static checks parse the complete
authorized file and inspect local links/indexed relationships without executing project code.
Project-code checks are optional, Mutation-edition actions and are never a terminal or arbitrary
command facility.

- The backend detects a fixed allowlist from bounded local manifests only: `npm test`,
  `npm run build`, `cargo check`, `cargo test`, `go test ./...`, and `python -m pytest`.
  The webview supplies only a project id, correction node id, detected check id and fingerprint;
  it cannot supply an executable, argument or shell fragment.
- Approval is explicit per project and exact check fingerprint. The fingerprint covers the check
  identity, displayed command, manifest path, fixed executable/arguments and complete bounded
  manifest bytes. It also covers the exact executable path, its native identity and complete
  BLAKE3, plus the sanitized PATH entries. Unpinnable unused PATH entries are omitted from both
  executable discovery and the child environment; an unpinnable entry supplying the executable
  being selected refuses the check. No system-directory allowlist bypasses pinning.
  The complete project, manifest, executable and retained PATH
  ancestor chains are retained and rechecked before process creation. Any manifest, executable,
  PATH object or ancestor change makes the stored approval inactive before execution.
- Approval copy states plainly that an allowlisted command is not a sandbox and runs project code.
  A correction snapshot can restore the checked file, but Code Hangar does not claim to undo
  arbitrary files or other side effects produced by that project's test/build process.
- On Windows, Rust starts the fixed executable directly with no free shell surface, null stdin,
  below-normal priority and a cleared/rebuilt environment. Cargo and npm receive offline flags;
  package audit, funding and update checks are disabled.
- The child is created with `CREATE_SUSPENDED`, assigned to a Windows Job Object, and resumed only
  after assignment succeeds. There is therefore no pre-assignment execution gap. The job kills on
  close, caps the active process count at 32 and caps job memory at 2048 MiB. A 120-second wall
  timeout terminates the whole job. Only 64 KiB per output stream is retained, and retained output
  passes through the local secret redactor before reaching the webview. When the primary process
  exits or times out, Code Hangar terminates the complete job before draining output, and the drain
  itself is bounded; a descendant that inherited stdout cannot hold the command open indefinitely.
- Only one project check may run at a time. The correction node is re-verified as belonging to the
  approved project, and the check is freshly re-detected before every run. The latest verified edit
  snapshot is exposed as a one-click correction restore after the result.
- These commands are compiled under `mutation`, not strict `core`. The deterministic static report
  makes no outbound call. A controlled project check executes the selected project's own code and
  dependencies outside a network sandbox; npm/cargo offline flags prevent package resolution but
  cannot prevent a manifest script, test binary or child process from using the network. The native
  approval says this explicitly. Release acceptance that requires zero egress runs in the documented
  VM/Sandbox profile with outbound networking blocked.

### Opening a tool in a project's folder

The project page offers one shortcut that starts a command-line tool the person already has
installed, already inside that project's folder, in a console window of its own. It is a
Mutation-edition action like the controlled checks, and it is deliberately narrower than a
terminal or a command facility:

- The backend offers a table of known tools (`crates/hangar-api/src/cli_shortcut.rs`, 23 names
  audited against each product's own documentation — the supported CLI command table).
  A tool is either one of those names or a bare command name the person typed themselves, and
  "bare" means letters, digits, dot, dash and underscore only: no folder separator, no space, no
  shell operator, no newline, at most 32 characters. The webview can never supply an executable,
  an argument or a shell fragment, and a name that no longer passes the rule is refused rather
  than launched. The launch command also requires that the name is in that project's saved list;
  a syntactically safe but unchosen name supplied through IPC is refused.
- Names too generic to be safe as a bare command (`agent`, `cn`, `i`, `q`) are deliberately not
  offered, and neither are tools that only work inside WSL (Plandex, Kiro CLI, OpenHands), which
  a console started here could never run.
- The project folder is passed to Windows as the child's working directory, never as text on a
  command line, so nothing in a folder name can become a command. A folder that is gone, or on a
  network path (which a console cannot use as its working directory), is refused in plain words.
- Every launch requires a Windows-native Yes/No confirmation showing the backend-validated
  command and project folder, with No selected by default. Control and direction characters in
  a stored path are escaped in the notice. The webview cannot supply an approval result. Cancel
  and failed notice display open nothing and do not mark a tool used. After Yes, the backend
  re-reads the project's choice and revalidates its folder and volume/file identity; a changed
  choice or folder fails closed before the console starts. Concurrent requests cannot queue more
  notices.
- The child is started with `CREATE_NEW_CONSOLE`, `cmd.exe /D /K` (disabling registry AutoRun)
  and `NoDefaultCurrentDirectoryInExePath=1`.
  The shell executable is the checked `cmd.exe` under the Windows system directory returned by
  `GetSystemDirectoryW`, never a name searched from the project folder, `PATH` or an environment
  variable.
  Both detection and the child console's `PATH` exclude relative, remote, substituted, linked
  and project-local directories, so a program sitting in the project folder cannot shadow an
  installed tool through the inherited `PATH`. Code Hangar keeps no handle on the child: no
  output is captured, read, logged, shown or waited on, and Code Hangar never stops it.
- The tool is the person's own program, started with the person's own permissions and never
  elevated. Code Hangar adds no network capability of its own and does not vouch for what the
  tool does, including anything it does on the internet; the copy says so on the control.
- Each project keeps **its own** list of tools, in the person's order, with the one it used last
  offered first (`project_cli_tool`). A project set up before that list existed keeps the single
  tool it had. Adding, removing and looking again change that list only: nothing is installed,
  uninstalled, started or configured about the tools themselves, and the copy says so. A
  connected AI app may add only a tool Code Hangar knows, and may remove one; opening a
  tool still asks the person in Windows.
- Detection looks at the filtered `PATH` and `PATHEXT` first, then at safe local folders tools are installed into
  (npm, pnpm, Bun, Cargo, Volta, Deno, scoop, `%LOCALAPPDATA%\Programs`), so a tool a command
  prompt would only find after a restart is still recognised. What was found is shown with its
  path, and a name that more than one program answers to says which one the safe child console
  would start. Detection is advice: the launch is never gated on it. A tool found only in a known
  installation folder may need that folder on the console's `PATH`; the tool's own window shows
  whether the bare name resolves.
- Tests prove the launch names the tool, resolves the Windows shell to a guarded absolute path,
  sets the folder as the working directory, sets `NoDefaultCurrentDirectoryInExePath`, requires
  native approval before spawn, revalidates the folder identity and chosen tool after approval, asks for
  a visible console, and contains none of
  `Stdio::piped`, `.output(`, `.wait(`, `CREATE_NO_WINDOW` or the shell's own launcher.

## Optional decision advice boundary

- Both shipped editions exclude the retired embedded inference worker and model packs.
  Research-only `local_intelligence` is not a shipping feature. Code Hangar without
  the AI Connector never links the
  provider gateway, HTTP client or MCP server.
- Connector has two AI entries, Jev and General AI . Explain with AI uses only General AI. Second opinion uses
  the entry the person picks for that ask (a default is saved in settings, and it is off
  until the person chooses one). A Jev key is never used by General AI and a General AI
  key never by Jev, even when both use OpenRouter. Keys never cross entries : an OpenRouter key saved for Jev is only ever used for Jev, so a key given
  for cheap Jev calls is never charged for general AI, and a person who wants both types it
  twice. General AI's options keep their own settings side by side and the person switches the
  active one with one click ; "General AI" in Second opinion is
  the active option, and a switch between preview and send, or while the answer is on its
  way, voids that request or answer. General AI reads only its own vault accounts (`ai-provider-api-key` and the legacy
  `anthropic-api-key`), Jev only its three (`jev-decision-api-key`,
  `jev-openrouter-decision-api-key`, `jev-compatible-decision-api-key`); every key read goes
  through one reader, and a test proves neither entry can read the other's key. When Second opinion uses General AI, it
  sends through General AI's own provider with that provider's own key or Codex sign-in.
  Consent is never inherited: every send of either entry still needs its own exact
  disclosure and explicit send. Saving settings sends nothing. Settings saved before the
  two entries existed load unchanged: `jev` becomes Jev at TypeSafe, `jev_compatible`
  becomes Jev at another address (even an address on openrouter.ai, which keeps its own
  key and is never turned into Jev at OpenRouter), and `explain_ai` becomes General AI. An
  unknown saved source loads as off, and settings that can't be read send nothing.
- Saving checks the settings and a typed key together (the key by the same rules the
  key save applies) before the settings or any key slot are written, and writes the
  key last. A refused save therefore never replaces a saved key; if only the key
  write fails, the key saved before is unchanged.
- Jev runs at TypeSafe (fixed https://api.typesafe.ai/v1/systemone, its own key), at
  OpenRouter (fixed https://openrouter.ai/api/alpha/decisions, its own key kept for
  https://openrouter.ai only) or at another address (the rules below). Maximum
  compatibility : TypeSafe is asked for `jev-latest` and
  OpenRouter for `~typesafe/jev-latest`, so a new Jev (1.14 and later) keeps working without
  a new Code Hangar. An answer from TypeSafe must name a Jev revision: `jev-` then
  dot-separated numbers, optionally followed by a dated build `-YYYYMMDD` (such as
  `jev-1.13.0`); one through OpenRouter must name a Jev revision, bare or under `typesafe/`
  (such as `typesafe/jev-1.13-20260917`), or that alias exactly. Any other model name is
  ignored, the revision that answered is shown with the answer ("Answered by Jev ·
  jev-1.13.0"), and the answer's shape, choice, probability and confidence checks apply
  unchanged to every revision. No
  redirect, automatic fallback or other endpoint receives a Jev key. A request to
  OpenRouter carries no Referer or X-Title header, and its HTTP 4xx messages follow the
  same excerpt rule as another address. An answer is labelled Jev only when it came from
  TypeSafe or OpenRouter; an answer from another address names that server's host and the
  model it returned. No model is bundled, downloaded or run by Code Hangar; "model" is only
  the name sent in the request.
- Jev at another address (a System One-compatible service on your PC or at an HTTPS address) uses the
  same wire protocol at an address the user types.
  The address is parsed with the `url` crate reqwest dials with (never hand-rolled
  string checks): https anywhere, http only for a loopback host, no userinfo, query,
  fragment or backslash, and the final URL is re-checked after every rewrite. Its
  optional key lives in its own single vault slot, stored with the origin (scheme,
  host and port) it was saved for, and is sent only to that exact origin: another
  path on the same origin receives it, another scheme, host or port never does. A
  key saved for an earlier origin stays removable. With no model name typed, the
  request asks for `jev-latest`. A model
  name, typed or returned, must be non-empty after trimming, at most 128 characters, with no
  whitespace or control characters; an answer naming any other model is ignored.
  Probability and choice validation are unchanged. On an HTTP 4xx, at most 200
  characters of the service's own error message are shown, with control characters
  removed and the key (and anything shaped like a key) hidden; markup is never shown.
- General AI, when it answers a second opinion, reuses the Explain with AI provider plumbing
  (local, API-key or Codex sign-in) with that provider's own loopback and key rules. It asks
  for a strict JSON answer `{"choice","reason"}`, described with placeholders that
  can't be read as an answer if copied; anything unparseable, with extra or
  duplicate keys, a copied placeholder reason, or a choice outside
  `yes`/`no`/`needs_user_review` is an error, never a `yes`. If General AI's settings
  change while it answers, the answer is ignored.
- Every source requires an exact disclosure (source, destination and body bound
  into the approval) and explicit send; secret/protection checks precede it; each
  send is audited under `decision_provider`; answers expire after 5 minutes. After the
  wait, the settings of the entry that answered are compared again, and a change drops
  the answer. For the Codex sign-in the disclosure is the text sent, and says that Codex
  also exchanges its own technical messages.
- Stop is a real stop. It is checked immediately before anything is sent: a stop
  pressed before then sends nothing and is audited as `stopped_before_sending`; a
  stop after the request may have left is audited as `cancelled`. For the Codex
  sign-in, which passes the findings on only at its last step (turn/start), each
  Second opinion request has its own stop flag (`codex_oauth::explain_with_stop`):
  a stop sets that flag, so it can never end another request that holds Codex's
  single slot, such as one from Explain with AI. The Codex session reads the flag
  before it starts (a request stopped before then starts nothing), at least every
  50 ms while it waits, after every reply (a reply that arrives with a stop is
  dropped, so a reply to thread/start never leads to turn/start) and before every
  write (a stopped request writes nothing). A stop the session sees before turn/start
  is written therefore keeps the findings on this PC. A request already sent can't
  be recalled; its answer is ignored.
- Host-built evidence includes coverage, omissions and blockers. Plan/evidence
  identity is rebuilt before sending and after the network wait. Invalid responses
  and changed evidence fail closed. Scores are not deletion-safety probabilities.
- Second opinion is offered before Delete and before Move in Review & clean, before Delete
  permanently in Recovery (one project at a time) and before removing a project from AI
  apps' lists. Its evidence is built by the host for each place and never contains file
  contents, absolute paths, registry paths or conversation text; Recovery evidence reads
  the stored preview and never builds one. The answer never selects a delete mode, ticks
  an acknowledgement, enables a button, passes a link hold or replaces a confirmation. The
  person can independently review a link warning and make that local choice without any model
  answer, then confirms the action as usual.
  - The place is picked by the host from a closed list (cleanup check, Review & clean
    Delete in one of its three modes, Review & clean Delete when a link holds the whole list
    (`reviewDeleteLinks`, in one of the three modes), Move, Recovery Delete permanently,
    Remove from AI apps), and each place asks a fixed question under the one question id
    `removal_review`. An approval for one place or one delete mode never sends for another.
  - Link hold : the place `reviewDeleteLinks` exists only while
    readable links pointing to the reviewed folder or above keep every file, none unreadable.
    AI advice boundary: its evidence carries no file, folder or link name and no
    path, so names in a repository can't steer the answer. Of the delete's facts it keeps
    only those in fixed words, counts and sizes (the inventory counts, the way to delete,
    how many files and folders are inside, when they were last changed); the target's and
    entries' names, the folder-name clue, file-type extensions, the .gitignore fact and the
    names of lockfiles or manifests are left out. It adds how many such links point to the
    folder itself or to a folder above it (and how many levels), in fixed words and counts,
    and what deleting past the link would do; the link subject is bound into
    the evidence identity. The holding links themselves are the one thing Code Hangar never
    follows, so they don't make the live check incomplete (live QA of 2026-09-26: they did,
    and Jev could only answer "Check this yourself"): each one, found again as a readable link
    exactly where the scan recorded it and still pointing to the target the findings were
    built from (read again from its own data, never followed; a link retargeted since counts as
    unverified), is stated in fixed words ("the link is kept and never followed; the size and
    last-changed date of every other recorded entry were checked now", the second half only
    when that is true: the live check compares size and last-changed date with the scan's
    record and reads no file's contents, so it never says "read and verified"). The list's
    other readable links whose target lies outside the project (owner direction of
    2026-09-26) are kept the same way and stated in fixed words ("1 other link in this list
    points outside the project…"): each one, found again naming exactly what it named when the
    findings were built and still pointing outside the project, doesn't make the live check
    incomplete either, and what each names is bound into the evidence identity and the post-wait
    check. The model answer remains advisory and is never a link-hold authority (see "Passing a
    link hold"). Anything else the live check can't verify
    (any other link, an entry it can't read, a path boundary, a ticked folder it couldn't list
    completely) still marks the evidence incomplete with its limitation and blocker, and a link
    Code Hangar can't read refuses the question outright. Ticked folders kept as one item are
    described in fixed words, counts and sizes only (kind, files, size, links kept inside;
    never a name). This question, and the plain Delete question when folders kept as one item
    are ticked, count from the list the delete check gathers, not from the scan record alone
    (26 Sep 2026: "It holds 0 files in 0 folders." had stood next to "5 files … listed now"):
    the files the delete would take (for this question, as a delete past the hold would take
    them), the private, protected and other files that stay, how many files and folders the
    folder holds and when they were last changed, and each ticked folder's files, all from
    that one list, read from metadata only (the files listed now inside ticked folders
    included; inside a folder kept as one item that stays, only what the scan recorded). As
    the delete does (adversarial review of 2026-09-26), a file private or protected by its
    name now stays, however the list got it, and so does a file with more than one name (a
    hard link: its number of names is read from its metadata through an attributes-only
    handle, never its contents); whether a file is open in another program can't be told
    without opening it, and no file is opened, so a limitation says the delete may take fewer
    files than counted. A list not every file of which could be checked (a last change or a
    number of names that couldn't be read) makes the findings incomplete, with its own
    limitation. That list, every file with its size, last change and what the delete does
    with it, is bound into the evidence identity. Owner direction of 2026-09-26 ("the AI
    advises"): the question also says what the host checked beyond names, and replaces the two
    general limitations with narrower ones. Any later link-hold pass is the person's independent
    local decision under the rules above, whatever answer the model gave.
    - Rebuild: for the folder being cleaned when it is a package or build folder, otherwise
      for each ticked folder kept as one item that was listed, Code Hangar's own fixed list
      (`review_evidence::ToolFolder`: node_modules for npm, Yarn, pnpm or Bun; .venv and venv
      for Python; target for Cargo, only next to Cargo.toml) picks the tool, and only that
      tool's fixed manifest and lockfile names are looked for in the folder that holds it
      (no-follow metadata; a lockfile counts only next to its own manifest). The fact says
      "The project has the manifest and the lockfile its package tool uses to rebuild the
      folder being cleaned (ecosystem: npm)", or that there is a manifest "but no lockfile, so
      a rebuild may pick different versions", or no manifest; that the delete may remove them
      too when they lie inside the folder being cleaned; and, when that folder isn't itself
      such a folder, how many of the list's files are inside such folders. It names only the
      tool family or the tools whose lockfile was found, never a folder or file. Only a
      provable "not found" (every folder on the way a local folder that isn't a link, the
      name itself not found) is "no manifest" or "no lockfile"; a name that couldn't be
      checked (a link, or a folder on the way that is a link or can't be read) is said so
      ("Code Hangar couldn't check whether the project has the manifest …"), here and in the
      other questions' lockfile, manifest and .gitignore facts (adversarial review of
      2026-09-26).
    - References: from Code Hangar's own link index (the relations Files with no known links
      reads: this project's Markdown links and workflow model references), it counts the
      project's files outside the folder being cleaned that link by path into it (a matched
      link to anything at or below it, or a Markdown link the index couldn't match whose path
      lands in a ticked folder kept as one item, whose files the index never holds), says
      what the index read ("as of the last scan (project docs and workflow files only)", or
      that it "isn't complete" while a family isn't ready; never "complete": it reads only
      the project's docs and workflow files, as the last scan found them) and that it doesn't
      read program imports. The inventory's known affected references are that same count
      (adversarial review of 2026-09-26: "Known affected references: 0" had stood next to
      "found 1 file … that links"). Only SELECTs run.
    - Limitations: what the index doesn't read always stays ("Code Hangar's link index reads
      only the project's docs (up to 1 MB each) and its workflow files, as the last scan
      found them. Links in any other file (program code, other Markdown files, private files)
      or in another project aren't read, so references from them may be unknown.");
      "References outside the analysed scope may be unknown." stays too while that index
      isn't complete (and the coverage is then incomplete). "Folder names are
      untrusted clues, not proof of regenerability." stays unless every package or build
      folder of the list has, outside the folder being cleaned, its manifest and a lockfile,
      and every file of the list is inside such a folder; then it is replaced by what still
      wasn't checked ("Code Hangar recognises a package or build folder by its name, from its
      own fixed list, and doesn't compare the files inside it with the lockfile.").

    After the usual post-wait checks, the send may keep a Yes (any Yes; the person sees any
    warnings the evidence carries) as advisory state for that exact list, way to delete and
    ticks, and any other answer removes that advisory state. It never creates, refreshes or
    removes the separate local approval. The delete flow never reads this model-answer state;
    it uses only the person's local approval described under "Delete from Review & clean".
  - Evidence may add facts that help the answer, built only from fixed words, counts, fixed
    file names and fixed file-type extensions: what the folder's name usually means,
    whether it contains source-code files, whether its files were all written together,
    whether the project's .gitignore lists it, and which lockfiles or manifests (such as
    package-lock.json or Cargo.lock) are present next to it or at the project root. A
    .gitignore is read on this PC, without following links, only to decide yes or no; no
    line of it is sent. For Remove from AI apps, only fixed app names and yes/no facts are
    sent, never the project's name or folder.
  - The Recovery evidence runs only SELECTs (`final_remove_facts.rs`), refuses a check that
    is missing, used, more than 5 minutes old or for another project, and is read again
    after the wait; a check used or expired meanwhile voids the answer.
- The first time a person reaches one of the four removal decisions while Second opinion
  was never set, a card asks "Want a second opinion before removing files? It's advice
  only." with Use Jev, Use General AI and Not now. An answer only saves the default entry
  (or opens that entry's setup, and saves it once it is set up) and is remembered on this
  PC; Not now isn't asked again until the person chooses Offer a second opinion again in
  Settings. The card sends nothing and never changes, blocks or enables the removal.
- Keys set up by an AI (Code Hangar AI Connector only; Code Hangar without the AI Connector has none of this code or text). Way A: a
  generic credential saved under an agreed Windows Credential Manager name
  (`code-hangar-import/jev-typesafe`, `code-hangar-import/jev-openrouter`,
  `code-hangar-import/general-ai`) is only reported as found, never read into the webview.
  Nothing is used without the person's click: Use this key checks it by that entry's own
  key rules, saves it into that entry's own slot (Jev's OpenRouter key bound to
  https://openrouter.ai) and **keeps** the waiting credential — Windows Credential Manager
  has no atomic delete-if-version, so an automatic delete could erase a newer key written by
  the source process between the read and the delete. The card says so and names the exact
  target to remove by hand. A refused key stays where it was and nothing is saved; **Remove
  it** likewise deletes nothing: it reports where the waiting key still is, and the deletion
  is left to the person. Both paths verify the credential's fingerprint first, so a key that
  changed in the meantime is reported rather than acted on. A key that would replace one
  already saved for the entry says so and needs a second confirmation (the backend refuses
  it otherwise). A General AI key names General AI's saved online service, can be saved while
  another General AI option is active ("Saved for api.openai.com, used when you choose Online
  AI service."), is bound to that service's origin, is refused while no online service
  address is saved, and is refused if that service changed after the person was shown it. Each move is audited without
  the key. A connected app can't send a key: it asks with `request_key_entry` and the person
  types the key in Windows' own key window, so the app never sees it (the older
  `request_key_save`, Way B, was retired on 31 Oct 2026; see Connected AI apps).
- Provider output is advice only. It cannot create eligibility, a mutation token, an approval or
  a link-hold pass. Existing executor protections, backup and local confirmation remain. Passing
  a link hold requires the person's separate local decision described above, independently of
  whether a model answered and independently of what it answered.
- General AI retains selected-content preview and secret checks. Connected
  applications reach file contents only through the `read_body` scope (granted by
  one-click Connect) via `call_app_action`; private and protected files still need
  the person's Windows yes, and `.ssh` never. Their reversible changes run only while
  "Let AI apps make changes" is on and "Pause all AI changes" is off, and every move
  or delete waits for the person's confirmation (see AI tools as clients (v3)).
  Independent tools of those applications are outside this boundary.
- Packaging excludes workers, ONNX resources and weights; signing receipts still
  bind every shipped artifact. No model quality gate is required for absent models.
  Signature, exact-artifact and clean-install acceptance remain mandatory.
