# Permanent removal contract

Status: **normative product and release gate; implementation evidence is still
required**.

Permanent removal is a primary Code Hangar capability. Safety must not turn it
into a hidden, globally disabled or file-by-file escape hatch. The product must
let the owner finish removing dead projects and genuinely release their storage
while refusing only the concrete objects whose recovery proof is incomplete.

This contract supplements `SECURITY_INVARIANTS.md` and the Phase 3 rules in
`docs/engineering_details_by_phase.md`. If a stricter invariant applies, the
stricter invariant wins. A release must not claim full removal merely because a
project was moved into a recovery folder.

## Product rules

1. The cleanup review is always discoverable when held project objects exist.
   Build/runtime unavailability is shown with a reason; it is not represented by
   hiding the feature.
   There is no persistent global opt-in switch in the primary flow: authority is
   granted only by the fresh, digest-bound confirmation for the exact batch shown.
2. The normal unit of work is a project or explicit multi-project batch. One
   structured confirmation and, when required, no more than one visible UAC
   consent cover that immutable batch preview.
3. Eligibility is fail-closed per object or atomic topology group. An unsupported
   object remains held with a stable reason and remediation; independent proved
   objects may proceed. Required parent directories remain until their blocked
   descendants are gone.
4. The elevated helper may capture and round-trip recovery objects. It has no
   generic path command and no delete/purge capability. Source disposition is a
   non-elevated, journaled, exact-handle operation after the proof-ready compare
   and set.
5. `backup_manifest/1` is content-only legacy evidence. It cannot authorize
   object-complete final removal or metadata-faithful cross-volume movement.
   That authority requires a verified `object_archive/2` proof for the exact
   object and topology group. Exception: Review & clean's *Back up, then delete*
   (see *Delete from Review & clean*).
6. Recovery archives remain after final cleanup. The interface must say so. A
   future action that erases every recovery copy is a different, separately
   specified irreversible workflow. Deleting project files without an
   `object_archive/2` proof is specified separately too: see *Delete from Review
   & clean*.
   For large/full cleanup, the default recommendation is a verified archive on a
   different volume; a same-volume destination cannot be described as whole-disk
   space recovery and requires an explicit warning before override.
7. A partial result is first-class. Code Hangar reports exactly what was deleted,
   what remains, why it remains and whether the original project root still
   exists. It never labels a residual tree as fully removed.

## Object archive v2

An object-complete proof is created from already-bound parent handles and a
short-lived authenticated capability. For each object the helper must:

1. duplicate the parent-bound source and `CREATE_NEW` archive handles, then
   prove that the archive handle resolves to the exact path committed in the
   authenticated capability before reading or writing archive bytes; for a new
   archive that path is derived from the one-shot nonce and global batch index.
   The proof is handle-only: the authorized parent directory chain is bound
   read-only (no delete sharing, reparse refused) and the archive handle's
   kernel-resolved path must equal that directory's resolved path plus the
   authorized leaf. The archive entry is never reopened by pathname, because a
   fresh partial archive is held share-0 and delete-pending until promotion;
2. reopen only the same FileId with the narrowly enabled backup, restore and
   security privileges;
3. capture the allowlisted Windows backup stream representation, including the
   unnamed data stream, extended attributes, the complete security stream and,
   for a file, at most one named data stream: the download mark
   (`Zone.Identifier`, at most 64 KiB). Any other named stream, a second mark or
   a larger one is refused;
4. write a bounded, checksummed `CHOBJV2` container;
5. restore it into a disposable object on the target NTFS volume;
6. recapture that object and require semantic equality;
7. recapture the still-bound source and require that it has not changed;
8. dispose of the scratch object through its exact handle; and
9. return a proof only after the archive is durable and scratch cleanup is
   complete.

Files and directories are separate objects; a directory archive never implies
that its children were captured. Tree topology is explicit and directories are
cleaned bottom-up. Hardlinks are an atomic topology group and physical storage is
counted once. Symlinks and junctions require a no-follow link-object profile that
captures and round-trips the reparse payload; their targets are never traversed.

The initial supported profile may be narrower than every NTFS feature, but the
limitation is per object. Cloud/recall objects, EFS without an encrypted raw-data
profile, unknown stream kinds, unproved external hardlinks, non-local filesystems
and identity drift are blocked with stable reason codes rather than silently
degraded to content-only copies.

### Final-disposition profile for v0.1.3

`object_archive/2` captures and round-trips one download mark, but archive
support does not by itself make the final unlink race-free. On NTFS, another
process can create a hardlink or a named stream while the default-stream handle
is open, even when that handle grants no write or delete sharing. A default-stream
oplock also does not cover those namespace changes.

The v0.1.3 parent therefore disposes a held object only through this conservative
same-handle sequence:

1. prove the reviewed FileId, one live pathname and the stream profile before
   arming disposition: the default stream alone, or the default stream plus one
   download mark (`Zone.Identifier`, at most 64 KiB). For a marked file the
   share-zero target also opens the mark with a share mode that admits no writer
   (the open fails while any writer holds it) and keeps that handle until the
   target closes, and the mark's bytes must equal the mark recorded in the
   committed archive, parsed from the held archive handle with the helper's own
   allowlisting parser. A mismatch keeps the topology group held with
   `identityChanged`;
2. persist `unprovedFinalProfile` with the delete intent;
3. arm delete-on-close on that exact handle;
4. require `DeletePending`, re-enumerate the stream profile and validate the
   mode-specific hardlink count (`FileDispositionInfoEx` and its legacy fallback
   expose different post-arm counts); and
5. clear `unprovedFinalProfile` only in the durable success CAS after the handle
   has closed.

A pre-existing or raced named stream other than that one mark, additional
hardlink or ambiguous query is blocked per object and remains recoverable; it
does not disable permanent removal for independent plain files. An object whose
named streams are outside the allowlist is blocked before UAC with
`unsupportedObjectStream`. The disposition guardian validates the same profile
on its duplicated handle and accepts a download mark only when its
authenticated bind frame says the parent bound one; the guardian receipt is
always held to the strict profile.

If the kernel accepts delete-pending but then refuses to cancel it after a failed
post-arm proof, the process retains the exact handle and the journal remains
`unprovedFinalProfile`. Recovery must never turn pathname absence in that state
into `permanently_deleted` or a reclaimed-space effect. Retaining a process
handle is not crash-safe, however: abrupt process or machine termination closes
it. For this archive-backed Recovery disposition, that compound
cancel-failure/crash case remains a release blocker until a separately signed
cancellation guardian or a stronger filesystem primitive is implemented and
proved. It must not be described as solved by unit tests. Review & clean's
delete modes make no archive promise and are treated in *Delete from Review &
clean*.

## Elevated helper boundary

The helper is a one-shot, mutation-only Windows executable. It is neither a
service nor a daemon and exposes no network surface.

- The parent creates a random, first-instance, remote-client-rejecting named pipe
  with a restrictive DACL before launch.
- Both peers verify PID, session, process start identity, image identity and the
  release signature before the parent sends the secret framing key.
- Authenticated frames bind protocol version, operation/batch identity, role and
  a strictly increasing sequence number. A second request or replay is refused.
- Large confirmed batches use one helper/UAC session and authenticated bounded
  chunks (stream schema `codehangar/elevated-stream/3`). The pre-UAC commitment
  contains every durable capability field, including source/archive identity and
  archive path; only process-local raw handle values are materialized lazily and
  excluded from that commitment. An item held back by the parent (its group failed,
  a folder above a kept item, or its own re-check failed) is journaled `blocked` with
  its own reason before its chunk is sent, and its slot carries the pre-UAC template
  with every handle 0, listed in `withheld_indices`. Both peers verify that a listed
  slot has no handle; the helper answers it `Blocked{parentWithheld}` without
  duplicating a handle or touching any path, archive or scratch name, and refuses
  any unlisted slot with a zero handle. A helper from the `/2` schema is refused
  at begin.
- The caller creates one CSPRNG transport nonce, persists it with the batch
  journal before UAC and the transport uses that exact nonce verbatim. Pipe,
  archive-partial and scratch names are derived from the persisted nonce plus
  global item index, so recovery never has to guess or scan for helper residue.
- Filesystem authority travels as duplicated, least-privilege parent handles;
  an unauthenticated command line never supplies arbitrary readable paths.
- Only `TokenElevationTypeFull` at high integrity is accepted. The helper enables
  exactly `SeBackupPrivilege`, `SeRestorePrivilege` and `SeSecurityPrivilege`,
  proves their effective state and restores the previous token state on every
  exit path.
- Production object-complete proofs require a release-identified parent and
  helper (see *Release identity of the helper* below). An explicit unsigned
  development mode is restricted to generated synthetic fixture roots and
  cannot authorize a real purge.

### Release identity of the helper

What the helper and parent trust, on every launch and in
`code-hangar-release-verify`:

- the owner's offline RSA-PSS root key, whose public half is embedded at compile
  time (`CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX`); a build without it
  refuses every release invocation;
- `code-hangar-release-manifest.json` next to the parent, signed by that root,
  which names the canonical parent and helper file names and the exact SHA-256 of
  each post-sign binary; both peers must be those exact bytes, at those names, in
  that manifest's directory, held open deny-write while they are checked;
- every existing check on top: first-instance local pipe, PID/session/start-time
  binding, nonce and key exchange, guardian identity and the identity policy.

What it no longer requires: a publicly trusted Authenticode chain. The release
ships without a publicly trusted code-signing certificate (the inner binaries
carry a self-signed signature), so on users' PCs WinVerifyTrust reports an
untrusted root. Authenticode is now observed and recorded, not required:
absent, self-signed, untrusted-root, expired or offline-revocation results are
accepted because the manifest hash, not the publisher chain, is the proof of
these exact bytes. A signature that is present but no longer matches the file
(`TRUST_E_BAD_DIGEST`), or a certificate the PC's owner explicitly distrusts or
revoked, is still refused. Development and QA identity policies are unchanged.

Residual risk: Windows shows no verified publisher for the app or the UAC prompt
of the helper, and SmartScreen warns at install. Someone who can replace files
in the install folder still cannot make the helper accept other bytes without
the owner's offline private key; a manifest from another real release only
pins that release's own exact binaries.

The command line contains only fixed protocol selectors, the pipe name and
parent identity. It contains no secret, object path, archive path, shell command
or delete verb.

## Batch lifecycle and crash safety

The server builds the preview from the complete persisted removal group, never
from a paginated activity log or the currently registered project list. A
confirmation capability is generated with the OS CSPRNG, expires quickly, is
single-use and is bound to the preview digest plus the selected topology groups.

The journal records batch and item intent before every side effect. The expected
states are:

```text
held -> archive_finalizing -> archive_verified -> delete_intent -> deleted
   \-> blocked / kept                 \-> delete_failed
```

If UAC is cancelled, zero source objects are deleted. A failed archive finalization
or a failed pre-delete re-check holds only that item's topology group, plus any
folder above a kept item, each with its own reason (`descendantKept` for such a
folder); other groups continue under the same UAC consent. Items the run never
reached are journaled `notReached` and stay held. A CAS loss, any error after a
claim, a proof-authority failure, an internal invariant or a journal write failure
still stops the run: the failing group keeps its own reason and every other
undecided item gets `notReached`. Once deletion has begun, Stop means “stop after the
current object, or after every pathname in its inseparable hardlink/topology
group”; the engine never splits an atomic group. Already deleted objects are not
recreated in holding. Only an explicit owner Stop may produce a clean
`cancelled` result. If the internal progress mirror fails, execution still stops
at the same safe group boundary, but the durable result is `interrupted` with an
internal-failure reason; it is never relabelled as though the owner cancelled.
A crash is reconciled by FileId/proof and absence checks. Recovery never
automatically
continues irreversible deletes: it records `interrupted_partial`, reports the
already completed items, and requires a new preview and confirmation for the
remainder.

After a physical delete, the item, held-entry lifecycle, batch/operation state
and space effect are committed together. Recovery must also reconcile a terminal
entry found beside a non-terminal operation, so a crash cannot leave history
that contradicts the disk.

## Space accounting

No scalar called “freed bytes” may combine different volumes or lifecycle
stages. Every preview and result separates, per volume:

- bytes already released from the original/source volume during a verified
  cross-volume quarantine;
- current allocated bytes in the recovery folder;
- allocated bytes projected to be released by final removal;
- allocated bytes retained by recovery archives/backups; and
- optional free-space-before/free-space-after observations, explicitly labelled
  noisy because unrelated processes can write concurrently.

Logical length is not physical allocation. Named streams and topology groups are
included in an exact measurement; otherwise the value is labelled estimated or
unknown. The UI must not sum volumes into a single “disk freed” headline.

## Required interface

The primary surface groups persisted removal groups into:

- **Ready to clean** — every selected topology group already has an
  object-complete proof;
- **Needs archive verification** — one batch elevation can finish the proof;
- **Blocked** — stable object/subtree reason and remediation; and
- **Restorable/history** — archives and prior outcomes.

The review dialog names the projects, volumes, eligible-object count, blocked
subtrees, retained archives and whether a residual project directory will
remain. Its acknowledgement is exact, for example:

> Delete 412 eligible held objects from C: and D:. Keep 3 blocked objects and all
> recovery archives.

Cancel has initial focus and focus returns to the launcher. Progress is exposed
through an accessible progress bar and polite live-region announcements. After
deletion starts, the control becomes “Stop after current object/group” with an
explicit explanation of partial completion and the atomic topology-group boundary.

The minimum command surface is:

- `mutation_final_remove_preview(scope)`;
- `mutation_final_remove_confirm(preview_id, preview_digest, topology_groups)`;
- `mutation_final_remove_batch_start(request)`;
- `mutation_final_remove_batch_status(job_id)`;
- `mutation_final_remove_batch_stop(job_id)`; and
- `mutation_recovery_dashboard()` for complete server-side aggregates.

`mutation_activity_log()` remains history only. The legacy one-entry command name
may exist temporarily as a fail-closed compatibility boundary, but no action-only
grant can reach an irreversible executor. The primary UI and release evidence
exercise only the batch contract.

## Delete from Review & clean

Product contract: deleting must not
require a trip through Recovery, and deleting without a backup must be possible.
Review & clean therefore offers **Delete…** next to **Move to recovery folder…**,
for the objects of one reviewed cleanup check. This is a separate irreversible
workflow from Recovery's final removal: it produces no `object_archive/2` proof,
never uses the elevated helper and never creates a recovery-folder entry.
`SECURITY_INVARIANTS.md` (Gate 3, *Delete from Review & clean*) holds the
normative text; this section records the design and its reasons.

### The three modes

1. **Back up, then delete** (recommended). The person picks a backup folder; a
   pick-time check refuses a folder inside the project, a protected location or
   one without enough space, and asks before using the project's own drive. A
   verified content-only `backup_manifest/1` backup is made for this check
   (it also copies the private and protected files the person ticked).
   The review then binds each file to its backup copy (same source stamp and
   BLAKE3); a file the backup doesn't cover stays. One default-No Windows
   question, asked before the backup, covers the backup and the delete. Its Yes
   is held for one check only: the same target, that backup, and exactly the
   files read when Windows asked (path, identity, size, time and content), for
   up to 5 minutes. If the check made after the backup lists anything else, the
   delete is refused without a question and waits for the person to look at the
   list and press **Delete {n} files**, which asks Windows again. While a chunk of up
   to 1,000 files is deleted, their backup copies are held open by handle, so a
   backup copy can't be swapped or removed under the delete. Code Hangar deletes
   that backup only when you delete it in Recovery (see *Deleting a backup*
   below).
2. **Send to the Recycle Bin.** No backup folder is needed; the files can be
   restored from the Windows Recycle Bin until it is emptied. See *Recycle Bin
   safety net* below.
3. **Delete permanently, no backup.** No copy of any kind is made. The dialog
   requires an explicit "I understand these files can't be recovered" tick, and
   the backend refuses the grant unless that acknowledgement is present and the
   count shown equals the reviewed count.

In every mode the review reads each file's volume, FileId, size, mtime and
BLAKE3 from one no-follow handle, the grant is bound to the review's digest,
mode and count, and the executor re-verifies each file under an exclusive
no-follow handle just before acting. Shared, in-use, multi-name and changed
files aren't deleted and are reported one by one. Links
(junctions, symbolic links, other reparse points) and cloud-synced entries stay
too : the Delete dialog lists each one by its
path ("12 links stay: node_modules\.pnpm\…"), and everything else is deleted.
A link is never read, followed or deleted, and neither is what it points to:
where each link points is read from its own reparse data without following it,
and every file in the list at or below that target stays ("30 files stay
because a link points to them"), listed by path. When a link's target can't be
read, the link is reported and every file in its folder stays. A file reached
through a kept link stays without being opened. A move still
refuses the whole list when it holds a link or a cloud-synced entry: a moved
folder must come back exactly, and links can't be recreated faithfully yet.
Empty folders are removed deepest first, only inside the reviewed target and
never through a link; a folder that holds a kept file or a kept link stays.

### Deleting a backup

Product contract: backups can be deleted in Recovery. Recovery ›
Backups › **Delete backup…** first shows the backup's folder, size and file
count and, worked out from the journal, whether it is the only copy of files
deleted with *Back up, then delete*, deleted with *Delete permanently, no backup*
when the journal records the same path and BLAKE3, or moved and later deleted
permanently. The count uses verified backup records. A manually recreated file
does not change the count, and a safety archive cannot restore a file. The warning reads: "This backup is the only copy of N files you deleted from <project>.
After this they can't be recovered." In that case an "I understand" tick is
required. A backup folder moved or renamed outside Code Hangar reads "Code
Hangar can't find this folder", and its deleted files still count. The delete is refused while files in a recovery
folder still need the backup, while it holds previous versions of edited files,
or while an action that uses it is unfinished. It deletes exactly the files the
backup's list records, inside the backup folder, each through a no-follow
handle after an identity and BLAKE3 check, then the list, then the folders it
emptied; anything else in the folder stays. Connected AI apps can't reach it.
`SECURITY_INVARIANTS.md` (Gate 3, *Delete a backup*) holds the normative text.

### Named streams

The content-only backup copies the unnamed data stream and, when the file has
one, its download mark (`Zone.Identifier`), byte for byte; no other named
stream. A backup copy is bound with the same download-mark profile wherever it
is checked or deleted. In *Back up, then
delete*, a file with any named stream other than `Zone.Identifier` (the download
mark) stays in place as "has hidden extra data", because deleting it would lose
data the backup doesn't hold. The executor must check the stream list again on
the exclusive handle after the delete is armed, and cancel that file's delete if
a stream appeared since the review. A file whose only named stream is
`Zone.Identifier` is deleted, and the download mark goes with it. In *Delete
permanently, no backup*, named streams are deleted with the file: the person
asked for the file to go, and the review reports how many files carry hidden
extra data.

### Why there is no cancellation guardian

The delete is the same production exact-handle path that Recovery's purge
(`purge.rs`) and rollback (`recover.rs`) already use: open share-zero and
no-follow, re-verify the hash, arm delete-pending on that handle (ignoring the
read-only attribute on that handle only), then require delete-pending and a link
count of 1 on the same handle before closing it. If a check fails, the
disposition is cleared and the file stays.

The compound case that blocks release for Recovery (the kernel refuses to cancel
delete-pending, then the process dies) doesn't break a promise here. The person
asked for the file to be deleted, no recovery archive claims to hold it, and a
raced extra hard link keeps the data under its other name, because delete-pending
removes only this name. In *Back up, then delete*, the one loss this case can
cause is a named stream that another program added after the review and that
the backup doesn't hold. That residual is accepted and recorded here; it must
not be described as solved.

### Size bound

A reviewed list holds at most 262,144 objects (`REVIEW_DELETE_MAX_OBJECTS`,
files and folders together). A larger list is refused before any grant, and the
person checks a smaller folder. The helper protocol's per-invocation limit
doesn't apply, because no helper is involved; the bound is sized for the native
200,000-file measurement in the acceptance run.

### Recycle Bin safety net

The Windows shell (`IFileOperation`) works by path, outside Code Hangar's handles, and Windows may
delete outright instead of recycling (no Recycle Bin on the drive, a size limit,
a policy). So Code Hangar:

- refuses, before any grant, everything Windows would not recycle: drives that
  aren't fixed or aren't NTFS, SUBST drives, drives whose Recycle Bin is off or
  whose size limit it can't read, items or batches bigger than the limit,
  batches that would make Windows empty older items, paths longer than 259
  characters, and names Windows would read as a different file (a trailing dot
  or space, a device name such as `CON`), each kept with its own reason;
- sends one item per shell call (a folder whose files are all ready and whose
  contents still match the review, or a single file), with no Windows prompt
  (`FOF_NO_UI`), on a dedicated thread;
- gives every file of the item a second name (a hard link) in a Code
  Hangar-owned folder on the same drive, journaled before the call;
- afterwards classifies each file by all the names of its FileId: a name under
  the person's own `$Recycle.Bin` means sent; only the original name means it
  stayed; only the safety name means Windows deleted it, so Code Hangar renames
  it back without replacing anything (same FileId, permissions, timestamps and
  streams), reports it and stops the batch; anything else is unknown and blocks
  further file actions until it is resolved;
- removes a safety name only through an exact handle, after proving another
  name under the Recycle Bin.

Known limits: folders recreated after an outright delete lose their own
permissions and timestamps, because the net covers files only; a file created
inside a folder item after the last check also goes to the Recycle Bin and is
reported; while safety names exist they raise link counts, so the mutation
exclusive guard keeps scans and object archives away. Sent items never become
recovery-folder entries, and no space counts as freed until the Recycle Bin is
emptied (Storage Sense may empty it later, so the interface always says "until
it's emptied", and Recovery shows a live status that never reads a failed lookup
as gone). A send Code Hangar can't settle keeps file actions paused until the
person picks one of three choices in Recovery's interrupted-action card: put the
files back, remove the safety copies that aren't a file's only name, or keep the
safety copies and continue. The mode is switched on in code
(`RECYCLE_MODE_READY = true`) after native
acceptance on two fixed NTFS drives, including the outright-delete safety-net
test; setting it to false hides it again.

### Crash and Stop

Stop takes effect between items. Each mode has its own reconciler, run at
startup before the generic one: an item whose delete intent was never journaled
is "not reached"; the same FileId at the original path is kept; a FileId
counts as deleted only when the natively measured not-found result (error 87 on
Windows 11 26200 NTFS, measured for native acceptance) comes from a lookup whose
hint is proved to be on the recorded NTFS volume, and the original path is gone
or names another object; a FileId found elsewhere is reported as moved, never as
deleted; anything else stays unknown and blocks further file actions. Recycle Bin
reconciliation classifies by names as above and never calls the shell again.
None of these actions is ever resumed, rolled back or reported as undone.

## Release gate

Permanent removal is not release-ready until all of the following are proved on
synthetic NTFS fixtures and then in the supervised clean-VM matrix:

- file and directory round-trip including ADS, EA, owner/group, DACL, SACL,
  mandatory label, supported attributes and timestamps;
- bottom-up project cleanup with mixed eligible and blocked subtrees;
- same-volume and cross-volume quarantine/restore/final-cleanup journeys;
- hardlink and link-object topology handling without following external targets;
- identity swaps, locks, archive corruption, insufficient space, UAC cancel and
  helper/protocol replay refusal;
- fault injection at every archive, journal, promotion and disposition boundary;
- same-handle pre/post disposition races for hardlinks and named streams, plus
  cancel-failure followed by abrupt process termination;
- both extended and legacy Windows disposition modes (the development machine
  may support only the legacy fallback, which is not evidence for the extended
  branch);
- truthful per-volume storage effects and residual-project copy;
- one confirmation/one elevation for a large batch; and
- a signed production helper packaged in both Code Hangar and Code Hangar AI Connector,
  while the strict core build contains none of it.

Real UAC, signing, installer, clean-VM and publication gates remain owner-gated.
No automated unit test or unsigned helper substitutes for those gates.
