# How files are deleted permanently

Code Hangar can delete files for good in three places:

- **Recovery › Delete permanently from the recovery folder** deletes files that were moved to a
  recovery folder.
- **Review & clean › Delete…** deletes the files of one reviewed cleanup check, with or without a
  backup.
- **Recovery › Backups › Delete backup…** deletes a backup.

This document says what each one does, why, and what is tested. The rules that must never be broken
are in [`SECURITY_INVARIANTS.md`](../SECURITY_INVARIANTS.md), section "Changing and deleting files".
If the two ever differ, the stricter one counts.

## Deleting from a recovery folder

1. The review is always reachable while a recovery folder holds files. No setting hides it, and none
   authorises a delete: only the confirmation of the exact batch shown does. When it can't run on
   this PC, the reason is shown.
2. The unit of work is a project or a chosen batch of projects. One confirmation, and at most one
   Windows permission question (UAC), covers the whole batch.
3. Each item is judged on its own. One that Code Hangar can't cover stays in the recovery folder
   with its reason, and the others go ahead. A folder stays until what must stay inside it is gone.
4. Every item needs a safety archive, an `object_archive/2` proof of that exact file or folder. The
   move's own backup (`backup_manifest/1`) keeps contents only and can't authorise this delete.
5. Safety archives and backups stay afterwards, and the dialog says so. Code Hangar has no way to
   put files back from a safety archive.
6. A partial result is a normal result. Code Hangar reports what was deleted, what remains, why, and
   whether the project's folder still exists. It never calls a folder with something left in it
   fully removed.

### The safety archive

The archives live in a `.codehangar-object-archive-v2` folder inside the backup folder. For each
item the elevated helper:

1. receives duplicated handles of the exact source and of a newly created archive file. It proves
   that the archive handle is the path the app committed to, from the held folder and the handle
   itself, and never opens it by path;
2. opens the same object again with the backup, restore and security privileges;
3. captures what Windows' backup format gives for it: the contents, extended attributes, the
   complete security information and, for a file, at most one download mark (`Zone.Identifier`, at
   most 64 KiB). Any other named stream, a second mark or a larger one is refused;
4. writes a limited, checksummed `CHOBJV2` file;
5. restores it to a temporary object on the same NTFS volume, captures that one too and requires
   both to be equal;
6. captures the source again and requires that it didn't change;
7. deletes the temporary object through its exact handle and reports success only when the archive
   is safely on disk.

Files and folders are separate items. An archive of a folder says nothing about what is in it, and
folders are deleted from the bottom up.

What Code Hangar can't cover stays in the recovery folder, each with its reason:

| Reason | What it is |
|---|---|
| `externalHardlink` | A file with more than one name (hard links) |
| `unsupportedReparse` | A link or junction |
| `unsupportedObjectStream` | A file with a named stream other than one download mark |
| `unsupportedEfs` | A file encrypted by Windows (EFS) |
| `cloudOrRecall` | A file managed by a cloud service |
| `nonNtfs` | A file on a drive that isn't NTFS |
| `identityChanged` | It changed since it was reviewed |
| `capacityBlocked` | It is beyond the 131,072 items one delete takes (`MAX_CAPABILITIES_PER_INVOCATION`) |

### The final delete

The app itself deletes, not the helper. On NTFS another program can add a hard link or a named
stream to a file while it is held open, even without permission to write or delete, so checking
first isn't enough. For each item, on one exclusive handle, the app:

1. proves the identity reviewed, a single name and the allowed streams. For a file with a download
   mark, the mark is held so nobody can write it and must be byte for byte the one in the archive;
2. records the intent to delete, marked `unprovedFinalProfile`;
3. marks the file to be deleted when its handle closes;
4. checks the delete state, the streams and the number of names again. If anything differs, it
   cancels and the file stays;
5. closes the handle, and only then records the item as deleted.

### The disposition guardian

Between steps 3 and 5 the file is on its way out. If a check failed there, Windows refused to
cancel, and the app ended, Windows would finish a delete that nobody proved. A second process, the
**disposition guardian**, closes that gap for all but the cases listed at the end of this section.

- One guardian runs for each item being deleted. It is the same signed helper program, started
  without administrator rights with the fixed argument `--final-disposition-guardian`, and verified
  like the helper (manifest, exact file, process, session, user and start time). If it can't start
  outside every job that would end it together with the app, the delete doesn't start.
- It gets a duplicate of the app's exact handle and an empty receipt file next to the safety
  archive, never a path to delete. Who it is, what it holds, where the receipt is and the protected
  key that authenticates it are recorded together with the delete intent, before anything is marked
  for deletion.
- The app and the guardian each check the marked file on their own handle. Only when both agree does
  the record change from `unprovedFinalProfile` to `finalProfileProvedHeld`. The guardian then
  checks once more, writes and flushes an authenticated receipt, closes its handle and says so, and
  only then does the app close.
- If a check fails, the app cancels, and if it can't, the guardian does. If the app dies or the
  connection breaks, the guardian keeps its handle and keeps trying to cancel, every 250
  milliseconds and without a time limit, until Windows proves that the delete is cancelled.
- After a crash, Recovery counts a missing file as deleted only with a valid receipt for that exact
  file and operation, and with proof that that guardian process ended. A missing file without that
  proof stays "unknown" and never counts as deleted or as freed space. A file that is still there
  goes back to waiting in the recovery folder.

What remains: if Windows refuses to cancel, and then the app and the guardian both end at once or
the PC loses power, Windows finishes the delete. The safety archive still exists, but Code Hangar
can't put a file back from it, and the item stays "unknown".

### The elevated helper

The helper runs once per batch and ends. It isn't a service, has no network code, can't delete an
original file and takes no paths or commands on its command line, only fixed selectors, the pipe's
name and the app's identity.

- The app creates a random named pipe that rejects remote clients, claims its first instance and has
  a restrictive DACL, before the helper starts. Both sides check process, session, start time,
  program file and release identity before the app sends the key for the messages.
- Messages are authenticated and bound to protocol, batch, role and a rising sequence number. A
  repeated or second request is refused.
- A large batch uses one helper and one Windows permission question, with authenticated chunks of 64
  items (`codehangar/elevated-stream/3`). What the person allowed covers every item, its identity
  and its archive path; only handle values are filled in later. An item the app holds back meanwhile
  is listed in `withheld_indices` with no handle, and the helper answers it as blocked without
  touching anything.
- The app creates one random value per batch and stores it before the Windows question. Pipe,
  temporary and archive names come from it, so after a crash Recovery knows the exact names instead
  of searching.
- The helper accepts only a full administrator token at high integrity. It turns on exactly
  `SeBackupPrivilege`, `SeRestorePrivilege` and `SeSecurityPrivilege`, checks that they are on, and
  restores the earlier state whenever it ends. It loads libraries only from System32.
- An unsigned development build works only on generated test folders.

**Release identity.** The app, the helper and `code-hangar-release-verify` trust the maintainer's
offline signing key, whose public half is built in (`CODE_HANGAR_RELEASE_ROOT_RSA_PUBLIC_BLOB_HEX`),
and `code-hangar-release-manifest.json` next to the app. That key signs the manifest, which names
both programs and their exact SHA-256. Both must be those exact files, with those names, in that
folder, and are held against writing while they are checked. A build without the key refuses.

The release has no certificate that Windows trusts publicly, so Authenticode is recorded but not
required. A signature that no longer matches its file (`TRUST_E_BAD_DIGEST`), or a certificate this
PC distrusts or that was revoked, is still refused. What remains: Windows shows no verified
publisher when it asks for permission, and SmartScreen warns when installing. Someone who can
replace files in the install folder still can't make the helper accept other files without that
private key.

### The batch and what a crash leaves

The backend builds the review from everything it recorded about the moved files, never from a page
of the activity log or the current project list. The review lasts 5 minutes. The confirmation is
random, used once and bound to the review's digest and the chosen groups. After the person answers
the Windows question, the facts are read again and must be the same.

Each item goes through `archiveFinalizing`, `archiveVerified`, `deleteIntent` and `deleted`, or ends
as `blocked`, `kept` or `deleteFailed`. Every step is recorded before it happens.

- Cancelling the Windows permission question deletes nothing.
- A failed archive or check keeps only that item, and any folder above it (`descendantKept`). The
  rest go on under the same permission. Items never reached are recorded as `notReached`.
- A lost record, an error after an item was claimed or a failed internal check stops the batch.
- Stop takes effect after the current item. Files already deleted don't come back. Only the person's
  Stop gives a `cancelled` result; a stop for an internal reason is recorded as `interrupted`.
- After a crash, what happened is worked out from identity, archive and absence. Recovery never
  continues a delete by itself: what is left needs a new review and a new confirmation.
- The item, its place in the recovery folder, the batch and the freed space are recorded together
  after each delete, so history can't contradict the disk.

### Space

Space is never added up across drives or stages. Each drive shows, apart from the others, what the
move freed, what the recovery folder holds now, what this delete would free, what safety archives
and backups keep using, and how the drive's free space changed. That last figure is only an
observation, because other programs write too. Code Hangar refuses to move files to another drive or
put them back on one, because a copy there wouldn't keep everything Windows stores with a file. So a
move by itself frees nothing. Logical size isn't the space used on the drive; a figure that isn't
exact is marked as an estimate or unknown.

### The dialog

The dialog groups the files into what can be deleted now, what must stay and why, the folders that
stay, and the safety archives that are kept. For each drive the person ticks an acknowledgement that
names the number of items and the drive. The first control in focus is the one that closes without
deleting anything, and focus goes back to where it was when the dialog closes. Progress is a
progress bar and polite announcements to screen readers, and Stop says what a partial delete means.

The commands behind it:

- `mutation_final_remove_preview(scope)`;
- `mutation_final_remove_confirm(preview_id, preview_digest, selected_topology_group_ids)`, which
  shows the Windows question;
- `mutation_final_remove_batch_start(request)`;
- `mutation_final_remove_batch_status(job_id)`;
- `mutation_final_remove_batch_stop(job_id)`;
- `mutation_recovery_dashboard()`, the totals of the Recovery page.

`mutation_activity_log()` is history only. The desktop command `mutation_final_remove_start`, which
deleted one entry, always refuses. For an AI app, the action of that name files a request that waits
for the person.

## Delete from Review & clean

**Delete…** sits next to **Move to recovery folder…** in Review & clean, so deleting doesn't need a
trip through Recovery and deleting without a backup is possible. It makes no `object_archive/2`
proof, never uses the elevated helper and never creates a recovery-folder entry. The rules are in
`SECURITY_INVARIANTS.md` ("Deleting from Review & clean"); this section explains them.

### The three modes

1. **Back up, then delete** (recommended). The person picks a backup folder. One inside the project,
   in a protected place or without enough space is refused, and the project's own drive is asked
   about first. The backup copies the contents of the files to delete, including the private and
   protected files the person ticked, and each file is then tied to its copy (same stamp and
   BLAKE3); a file without one stays. One Windows question, asked before the backup, covers the
   backup and the delete. Its yes lasts up to 5 minutes, for the same target, that backup and
   exactly the files read when Windows asked. If the check after the backup lists anything else,
   nothing is deleted and the person looks at the list and presses **Delete {n} files**, which asks
   Windows again. While up to 1,000 files at a time are deleted, their backup copies are held open.
   Code Hangar deletes that backup only when you delete it in Recovery (see "Deleting a backup"
   below).
2. **Send to the Recycle Bin.** No backup folder is needed. The files can be put back from the
   Windows Recycle Bin until it's emptied.
3. **Delete permanently, no backup.** No copy of any kind is made. The dialog asks for an "I
   understand these files can't be recovered" tick, and the backend refuses without it or if the
   count shown isn't the count reviewed.

In every mode, files another project uses, open files, files with more than one name and files that
changed aren't deleted and are reported one by one. Private files, protected files, the Git history,
folders kept as one item and shared caches stay unless the person ticks each kind for this delete.
Everything in a `.ssh` folder always stays.

Links and cloud-synced entries stay too. The dialog lists each by its path, and every file a link
points to stays with it. A move refuses the whole list when it holds one, because a moved folder
must come back exactly and Code Hangar can't recreate links faithfully. Empty folders are removed
from the deepest up, only inside the reviewed folder and never through a link.

### Deleting a backup

**Delete backup…** first shows the backup's folder, size and number of files and, from the journal,
whether it is the only copy of files deleted with *Back up, then delete*, deleted with *Delete
permanently, no backup* (when the journal records the same path and BLAKE3), or moved and later
deleted permanently. Only checked backups count as another copy: not a file someone recreated by
hand, and not a safety archive. The warning reads "This backup is the only copy of N files you
deleted from <project>. After this they can't be recovered.", and an "I understand" tick is then
required. If the backup folder was moved or renamed outside Code Hangar, the dialog says "Code
Hangar can't find this folder" and its deleted files still count.

The delete is refused while files in a recovery folder still need the backup, while it holds
previous versions of edited files, or while an action that uses it is unfinished. It deletes exactly
the files the backup's list records, each through a no-follow handle after an identity and BLAKE3
check, then the list, then the folders it emptied. Anything else in the folder stays.

A connected AI app can only ask for this. The request waits for the person, as
`SECURITY_INVARIANTS.md` ("Requests: folders, backups, moves and deletes") describes.

### Named streams

A backup copies a file's contents and its download mark (`Zone.Identifier`), byte for byte, and no
other named stream. In *Back up, then delete* a file with another named stream stays ("has hidden
extra data"), because deleting it would lose data the backup doesn't hold. The streams are checked
again on the exclusive handle once the delete is armed, and the delete of that file is cancelled if
one appeared. In *Delete permanently, no backup* named streams go with the file, and the review says
how many files have them.

### Why this delete has no guardian

Each file is deleted on one exclusive, no-follow handle: check the hash, mark it for deletion, then
require the delete state and a single name on that same handle before closing it. If a check fails,
the mark is cleared and the file stays.

If Windows refused to clear the mark and the app then ended, the file would still go. That breaks no
promise here: the person asked for the file to be deleted, no safety archive claims to hold it, and
a hard link added meanwhile keeps the data under its other name. The one possible loss is a named
stream that another program added after the review and that the backup of *Back up, then delete*
doesn't hold. That risk is accepted, not solved.

### Size limit

A reviewed list holds at most 262,144 objects (`REVIEW_DELETE_MAX_OBJECTS`, files and folders
together). A longer list is refused before any confirmation, and the person checks a smaller folder.

### Recycle Bin safety net

The Windows shell (`IFileOperation`) works by path, outside Code Hangar's handles, and may delete
outright instead of recycling. So Code Hangar:

- keeps in the project, each with its reason, everything Windows wouldn't recycle: files on a drive
  that isn't fixed or NTFS, on a `subst` drive, or whose Recycle Bin is off or has a limit it can't
  read; items or batches over that limit, or that would make Windows empty older ones; paths over
  259 characters; and names Windows would read as another file (a trailing dot or space, or a device
  name such as `CON`);
- sends one item per call, a file or a folder whose files are all ready, with no Windows prompt
  (`FOF_NO_UI`);
- gives every file of the item a second name first, a hard link in a folder of Code Hangar's on the
  same drive, recorded before the call;
- then looks at all the names of each file. A name in the person's own `$Recycle.Bin` means sent.
  Only the original name means it stayed. Only the second name means Windows deleted it: Code Hangar
  renames it back without replacing anything, reports it and stops. Anything else is unknown and
  pauses file actions until it is settled;
- removes a second name only through its exact handle, after proving that the file has another name
  in the Recycle Bin.

Known limits: a folder recreated after an outright delete loses its own permissions and dates; a
file created inside a folder after the last check also goes to the Recycle Bin and is reported. No
space counts as freed until the Recycle Bin is emptied, which Windows may do on its own. When a send
can't be settled, Recovery offers three choices: put the files back, remove the second names that
aren't a file's only one, or keep them and continue.

This mode is switched on in code (`RECYCLE_MODE_READY = true`); setting it to false hides it.

### Crash and Stop

Stop takes effect between items. After a crash each mode has its own way to work out what happened,
run when Code Hangar starts. An item whose delete intent was never recorded is "not reached". The
same file at its original path was kept. A file counts as deleted only when Windows' own "not found"
(error 87) comes from a lookup proved to be on the recorded NTFS drive and the original path is gone
or names something else. A file found elsewhere is reported as moved. Anything else stays unknown
and pauses file actions. None of these deletes is ever resumed, rolled back or reported as undone.

## What is tested before a release

**Automatic tests**, on generated files in temporary folders (`crates/hangar-mutation/src/` in
`final_remove.rs`, `object_archive.rs`, `elevated_helper.rs`, `elevated_protocol.rs`,
`elevated_transport.rs`, `recover.rs`, `review_delete.rs`, `backup_delete/` and `recycle/`, and
`crates/hangar-mutation/tests/adversarial_battery.rs`):

- the review and its confirmation belong together, and a confirmation works once;
- items that must stay are held back while the others go, folders go from the bottom up, and Stop
  works between items;
- archives of plain, read-only and downloaded files and of empty folders are written, restored and
  compared, and other named streams are refused;
- altered, repeated or out-of-order messages to the helper are refused, and so are wrong manifests,
  hashes and signatures; the helper's library loading is restricted;
- the guardian cancels after the app dies, including real child processes that are ended, and
  altered, repeated or missing receipts are refused;
- a crash at each recorded step is settled correctly;
- long paths, Unicode names, read-only and locked files, very large folders, a move or restore to
  another drive, a conflict on restore, and each Review & clean delete mode;
- the second question, the ticks and the refusals in the window (`apps/desktop/src/__tests__`).

**On request:**

- `scripts/acceptance-v011.ps1 -Lane Gate3` runs one whole delete from Recovery on real files
  (`gate3_final_remove_journey_on_real_files`), with a stand-in for the helper's transport. It
  proves nothing about the signed helper, the Windows permission question or the guardian;
- the tests that use the real Windows Recycle Bin, which are skipped unless
  `CODEHANGAR_RECYCLE_TEST_DIR` names a folder for them;
- `scripts/build-d4-qa-set.ps1` and `scripts/verify-d4-qa-set.ps1` build and check a signed set of
  programs with an identity of its own, so a person can walk through real deletes with the real
  helper;
- `scripts/sandbox-lifecycle.ps1` installs, starts and uninstalls the app in Windows Sandbox.

**Not covered by any automatic test**, only by that walk when someone does it, or not at all:

- the signed helper started through a real Windows permission question;
- owner, audit rules and integrity label round trips with real administrator privileges (the tests
  replace the two privileged opens);
- extended attributes;
- power loss, and the app and the guardian ending at the same moment;
- both ways Windows can mark a file for deletion (`FileDispositionInfoEx` and the older one) on the
  same PC.
