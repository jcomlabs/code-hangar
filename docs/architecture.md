# Architecture Notes

## Stack

- Tauri v2
- React
- TypeScript
- Rust
- SQLite
- SQLite FTS5 for Markdown/context files only

## Layers

1. Windows shell ingress and UI shell
2. Navigation and preview
3. Read-only inspection core
4. Disk accounting
5. OperationPlan/Risk Report preview
6. Mutation
7. Local agents

Mutation is compiled only with the `mutation` feature, and local agents (connected AI
apps and the CLI) only with `agent_automation`, in Code Hangar AI Connector.

## Crates

Under `crates/`:

- `hangar-core`: shared types, secret masking and the one slot for native Windows questions
- `hangar-db`: encrypted SQLite catalog, migrations and queries
- `hangar-fs`: filesystem walk, file identity and disk usage
- `hangar-nav`: navigation tree, recent, pinned and quick open
- `hangar-preview`: safe Markdown and file preview
- `hangar-protect`: private files and Protected Zones
- `hangar-security`: encryption, redaction and the security status
- `hangar-jobs`: background job runner
- `hangar-discovery`: finding projects and conversations from AI apps' own records
- `hangar-graph`: local links between files, models and workflows
- `hangar-accounting`: space accounting for the cleanup check
- `hangar-plan`: the read-only cleanup check (plan and risk report)
- `hangar-mutation`: backup, move to a recovery folder, restore and delete (`mutation` feature)
- `hangar-intelligence`: offline, advisory interpretation; never authorizes file changes
- `hangar-api`: typed commands shared by the desktop, the agent broker and the MCP server
- `hangar-ai`: AI Connector only; the person's own AI provider and Jev, the only outbound network code
- `hangar-agent`: the local agent protocol and named-pipe transport (`codehangar-agent/2`)
- `hangar-credentials`: local credential handling, with no network client
- `hangar-mcp`: the connected-AI-app (MCP) server runtime over stdio
- `hangar-appconfig`: safe registration of the MCP server in each AI app's settings file
- `hangar-test-fixtures`: test-only fixtures, including a fake credential vault

Under `apps/`:

- `desktop`: the Tauri v2 + React desktop app (`desktop/src-tauri` is its Rust side)
- `cli`: `code-hangar.exe`, the AI Connector's command-line client for AI tools
- `mcp-server`: `code-hangar-mcp.exe`, the connected-AI-app server an AI app starts
- `local-model-worker`: retired research worker; not shipped in either edition

## Rule

Read-only core must compile and run without mutation and without agent automation.

## Windows shell ingress

The installed Windows app can receive an existing local file or folder from a
file association, `Open with`, or a File Explorer context menu. This ingress is
navigation-only. A file request first takes a DB-independent path: it validates
the raw absolute local path, inspects reparse/cloud identity before canonicalisation,
and applies the bounded no-recall preview policy without waiting for SQLCipher,
migrations, project registration or scan creation. That provisional Viewer is
painted from at most 256 KiB before catalog work begins; a DB-independent full
bounded preview replaces it after that frame. Multiple Explorer requests all take
this immediate lane, while only the newest untouched destination proceeds to
project attachment. Once the inventory is ready, a file inside a registered
project is promoted into that project, reusing the registered root exactly as it
is (a paused root is not scanned); promotion replaces the provisional route/tab
rather than leaving a false project in navigation. Any other file stays in the
Viewer. An unknown folder pauses at a UI choice: Viewer reads only that folder;
Automatic finds the nearest marker-bearing ancestor (with a local fallback);
Manual validates a user-selected containing root. For the project modes the
normal read-only scan then updates navigation in the background and may refresh
local AI-app correlation.

The Viewer is a separate surface with its own state, not a hidden project. It
creates no scan root (ad-hoc or registered), project, node, navigation, Recent,
pinned, comment, search-index, change-evidence or edit-snapshot row, starts no
scan and no correlation, and nothing from it reaches Overview, search, Quick
Open, duplicates or connected AI apps. Every Viewer read uses the DB-free
preview path with the default Protected Zone policy applied to the full path
(no reveal, no relaxed preview). A Viewer folder is listed one directory level at
a time on request (bounded, names and metadata only); a local link resolves only
inside the opened folder (or the opened file's own folder). Ad-hoc roots left by
earlier versions are removed at startup before the catalog is used, keeping their
notes and comments as for a removed project. The ingress cannot accept a
URL/UNC/mapped-network path or add network access.

In editions with local file actions a Viewer file can be edited once the person
turns editing on for that one file. A save is refused unless the catalog is open
and shows the file is outside every registered root; it revalidates the path,
refuses sensitive and protected files, read-only files, files another app holds,
text it can't read exactly and oversized text, and binds one handle that denies
other writers and deleters to the identity inspected before the open. Text is
edited and saved in the file's own encoding (UTF-8, UTF-16 with a mark, or the
PC's ANSI code page; `hangar_db::decode_for_edit` / `encode_for_edit`). While
the person types, drafts (soft saves) are kept in Code Hangar's `viewer-drafts`
folder and never touch the file. A real save first records itself as pending in
`viewer-versions` (keyed by a hash of the file's drive, its volume serial
number, and its normalised path on that drive; exact letter case under a
case-sensitive folder; see `viewer_volume`), keeps the exact previous bytes as
an old copy `<stem>.old<ext>` in Code Hangar's own `old-copies` folder,
mirrored by the drive and the path on it (`vol-<serial>\…`, so two drives that
get the same letter never share old copies, a journal or a draft; records an
earlier build kept by drive letter stay listed and usable; a drive whose serial
can't be read isn't edited) (next to the file only when the person turns that on, and
never for a file in a folder AI tools load by themselves; an existing old copy
moves to `.old.old`, with no limit; renames are handle-bound, relative to a
held folder handle, and never replace anything, see `inplace_write`), then
writes in place through that handle
(keeping hard links, alternate data streams, permissions, owner and creation
time), re-reads and verifies the written hash, marks the save done and deletes
the draft it saved. A put back never deletes a draft, and Start over never
erases drafts or old copies of Viewer files. Previous versions an older Code Hangar kept in
`viewer-versions` are never pruned, survive Start over › Keep Recovery and are
erased by Erase Recovery too.

Project files are edited only through their project, never through the Viewer.
A project save refuses a read-only file before anything is recorded, then keeps
a verified off-project snapshot and replaces the file with temp + rename (crash
atomic). A project file with a download mark (`Zone.Identifier`) is still refused
by the bound-handle read profile before anything is recorded; the replace step
already carries the mark over to the new file for when that profile accepts it. A
file with more than one name (a hard link) is written in place through the same
kind of identity-bound handle instead, so every name sees the change; the handle's
own link count must confirm several names, and a save whose count of names can't
be read is refused rather than split the link. A failed in-place write is put
back through that handle, or its verified previous version is kept for Restore,
which accepts the torn, possibly non-text bytes as the version it replaces. A
save that fails before the file changes removes the previous-version record it had
prepared (saved copy first; if the copy can't be removed the record stays). A save
is recorded under the lowest registered project that lists the file, never under
a leftover ad-hoc root. Previous versions waiting for their file (after Start over
or a project removal) are relinked only to registered projects, never to a
leftover ad-hoc root, so they stay visible in Recovery.

Local and Connector builds share a named single-instance lease because they
share the same encrypted catalog. A secondary launch leaves a size-bounded,
one-shot DPAPI-protected path envelope for the primary instance; the Tauri event
contains no path and only tells the frontend to drain the managed queue.

## Resident awareness and local change timeline

The Windows base application can optionally register its exact executable in the
current user's `Run` key with a `--background` argument. That launch destroys the
bootstrap WebView and keeps only the native notification-area menu plus resident
service; the WebView and UI hydration (project lists, dashboard summaries and
global session discovery) are created on first explicit open. Closing `main`
destroys its WebView to stop deferred hydration but keeps the native resident
process; the next activation recreates it. Only the tray's explicit Exit action
ends the resident process.
Context-classification policy is keyed by an explicit version, but upgrades are
lazy: startup records the marker in constant time and each project's next normal
scan applies the current policy. A large encrypted catalog is never swept merely
because Windows started the resident process.

One bounded loop reuses Phase 4 watcher signals and the existing cancellable,
read-only scanner. Every 30 seconds it checks only registered-root metadata.
This quick pass is strictly detection-only: it neither queries the large
encrypted navigation catalog nor lets changing Markdown, build output or AI
session files promote it to a whole-root scan. Focused context fingerprints run
while the relevant project is open. A six-hour safety pass (or the explicit
tray refresh) selects only the least-recently scanned root to close gaps such as
newly-created nested files. Reconciliation admits one root at a time, uses one
below-normal-priority worker with small batches and explicit yields, yields
whenever any other scan is running, and skips disabled, missing, empty and
leftover ad-hoc roots. There is no updater, network listener, telemetry or second
scan engine.

Registered-root inventory is delta-reconciled. A repeat scan keeps stable
navigation/node identities, performs no write for unchanged items, inserts or
updates only changed paths, and removes disappeared paths only after the walk
completes. Expensive aggregate/link rebuilding is skipped for a no-op scan; an
interrupted scan keeps the last complete navigation visible and marks the root
as needing another pass. Resident finalization also defers whole-project
footprint, Markdown-relationship and workflow/model projections; foreground
scans refresh those derived views, while navigation, indexed Markdown and the
change timeline remain current in the resident path. The scanner carries the
last completed body fingerprint into the one-worker resident pass: unchanged
Markdown/context files are never reopened, while new/changed bodies still use
the no-recall content gate and refresh FTS. Generated/protected containers are
opaque during resident scans, so their recursive footprint is measured only by
an explicit foreground scan.

After a completed registered-root scan, `hangar-db` compares the new navigation
metadata with the previous baseline inside the encrypted catalog. It retains a
bounded created/modified/removed event timeline containing project/node/path,
mtime and size metadata only. The first scan is a silent baseline. App names are
joined later from existing project correlation and mean only that an app knows
the project; they are not attribution evidence.

## Cloud-backed project roots

OneDrive projects use the same registered-root, navigation, correlation and
resident pipelines as projects elsewhere. At process start, `hangar-fs` switches
Windows from placeholder-disguise compatibility to exposed-placeholder mode.
Identity inspection can then distinguish an online-only `cloud_placeholder` from
a materialized `cloud_local` Cloud Files reparse point. Both retain their physical
reparse identity so mutation code remains conservative.

Directory and filename enumeration is metadata-only. A materialized Cloud File
may be indexed or previewed through a shared `OPEN_NO_RECALL` reader; a symlink,
junction, unknown reparse point or online-only placeholder is refused before body
bytes are read. The opened handle is checked again to close the metadata/open race.
The proof includes every ancestor, and scan roots/subtrees are revalidated before
canonicalisation at both registration and worker start, so replacing a known root
with a junction cannot redirect a resident or interactive scan.
SQLite discovery also holds no-recall handles for the database and existing WAL,
SHM or journal sidecars while the read-only connection is alive. If a provider
dehydrates an item between inspection and open, the read fails closed and the
scanner refreshes the stored identity to Cloud-only.

Global discovery deliberately has no broad OneDrive Documents/Desktop source.
Projects inside OneDrive still arrive from registered roots and app/session
registries. An explicit **Search a folder or drive** of a cloud-backed root is capped at depth 8,
10,000 directories and 10 seconds for its exploratory marker walk. No code path
changes a OneDrive pin or requests hydration; the user materializes a file through
Windows Explorer when desired.


## Phase-specific engineering detail

The current product ships no embedded inference worker or model packs. Local
keeps deterministic evidence and manual review; AI Connector adds two independent,
explicitly configured capabilities: Jev Choice and general AI. Neither supplies
operation authority. Provider networking remains confined to `hangar-ai` in the
desktop AI Connector; the separately spawned stdio MCP connector uses only the
network-free `hangar-credentials` boundary and has no HTTP/DNS/TLS transport in its
locked Cargo tree. See [the current capability contract](local-intelligence-and-connector.md)
for disclosure, credentials and approval boundaries.

The retired `local_intelligence` feature remains research source, excluded from
both shipped editions. [The historical design](local-intelligence.md) records
that experiment; it is not a release requirement or a product configuration.

Detailed algorithms, schemas and risk-tier definitions for Phase 1.5 onward are kept in `docs/engineering_details_by_phase.md`. This keeps the first implementation pass focused while preserving the exact engineering detail needed later.

The file must not be used as permission to implement mutation, backup/quarantine or agent automation before their phase gates are passed.
