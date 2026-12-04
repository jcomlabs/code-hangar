// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import {
  backendErrorText,
  backendMessageLine,
  moveLeftEveryFileInPlace,
  plainByteSize,
  presentBackendError,
  presentBackendMessage,
  technicalDetailsAddSomething,
  type BackendMessage,
  type BackendMessageTone
} from "../backendMessage";
import { BackendMessageDetails } from "../BackendMessageDetails";

// Every `raw` below is real backend text, copied from the Rust crates (the
// format string with its placeholders filled in). "old" rows are the wording
// shipped before 2026-09-24: journals, permanent-delete items and scan issues
// saved by those versions keep it on people's PCs, so it must keep reading
// well. "new" rows are the rewritten wording from the same Rust call sites.
// `DbError::FileRead` refusals reach the frontend with the "file read error: "
// prefix, so the old rows carry it exactly as the UI receives them.

interface Row {
  source: string;
  raw: string;
  code: string;
  tone: BackendMessageTone;
  headline: string;
  detail?: string | null;
  detailIncludes?: string[];
  nextStep?: string | null;
}

const ROWS: Row[] = [
  // --- cleanup check no longer matches: old and new wording -------------------------
  {
    source: "old hangar-api lib.rs:2213 (FileRead)",
    raw: "file read error: Operation Plan is stale. Rebuild the preview before entering mutation mode.",
    code: "checkOutdated",
    tone: "refused",
    headline: "Files changed since the cleanup check.",
    detail: "Nothing was backed up or moved.",
    nextStep: "Press Check again, then back up again."
  },
  {
    source: "new hangar-api concrete_items_for_plan",
    raw: "Files changed since the cleanup check, so Code Hangar didn't start this. Nothing changed. Press Check again, then back up again.",
    code: "checkOutdated",
    tone: "refused",
    headline: "Files changed since the cleanup check.",
    detail: "Nothing was backed up or moved.",
    nextStep: "Press Check again, then back up again."
  },
  {
    source: "old hangar-api lib.rs:2208 (FileRead)",
    raw: "file read error: Operation Plan envelope was altered. Rebuild the preview before mutation.",
    code: "checkOutdated",
    tone: "refused",
    headline: "This cleanup check no longer matches the project.",
    nextStep: "Press Check again, then back up again."
  },
  {
    source: "old hangar-api lib.rs:2217 (InvalidInput, no prefix)",
    raw: "The concrete backup/move scope changed. Rebuild the review before mutation.",
    code: "checkOutdated",
    tone: "refused",
    headline: "Files changed since the cleanup check."
  },
  {
    source: "old hangar-api lib.rs:2224 (FileRead)",
    raw: "file read error: Operation Plan relationship evidence is incomplete. Finish the inventory and relationship rebuild before mutation.",
    code: "linkCheckRunning",
    tone: "refused",
    headline: "The link check hasn't finished.",
    detailIncludes: ["can't tell yet what else uses these files", "Nothing was backed up or moved."],
    nextStep: "Let the scan finish, then press Check again."
  },
  {
    source: "new hangar-api concrete_items_for_plan",
    raw: "The link check hasn't finished, so Code Hangar can't tell yet what else uses these files. Nothing changed. Let the scan finish, then press Check again.",
    code: "linkCheckRunning",
    tone: "refused",
    headline: "The link check hasn't finished.",
    nextStep: "Let the scan finish, then press Check again."
  },
  {
    source: "old hangar-api lib.rs:2239 (FileRead)",
    raw: "file read error: Recoverable accounting is incomplete; mutation is blocked until every relevant subtree and relationship family is proven.",
    code: "linkCheckRunning",
    tone: "refused",
    headline: "Code Hangar hasn't finished checking every folder here.",
    nextStep: "Let the scan finish, then press Check again."
  },
  {
    source: "old hangar-api lib.rs:2230 (FileRead)",
    raw: "file read error: Operation Plan contains partial or opaque inventory evidence. Resume the scan before mutation.",
    code: "notFullyScanned",
    tone: "refused",
    headline: "Some folders here weren't fully scanned.",
    nextStep: "Re-scan the project, then press Check again."
  },
  {
    source: "old hangar-api format_validation_issues (FileRead)",
    raw: "file read error: Operation Plan revalidation failed for 2 items. C:\\Projects\\demo\\link: reparse/symlink/junction removal is disabled until reversible link journaling exists C:\\Projects\\demo\\notes.md: file identity, size, or modification time changed since the preview was built",
    code: "itemsBlocked",
    tone: "refused",
    headline: "2 files can't be handled safely right now.",
    detail: "Nothing was backed up or moved. C:\\Projects\\demo\\link: a link (junction or symlink). C:\\Projects\\demo\\notes.md: changed since the cleanup check.",
    nextStep: "Re-scan the project, then press Check again. If some still can't be handled, run the cleanup check on a folder or file without them."
  },
  {
    source: "old hangar-api format_validation_issues, links only",
    raw: "file read error: Operation Plan revalidation failed for 1 item. C:\\Projects\\demo\\link: reparse/symlink/junction removal is disabled until reversible link journaling exists",
    code: "itemsBlocked",
    tone: "refused",
    headline: "1 file can't be handled safely right now.",
    detail: "Nothing was backed up or moved. C:\\Projects\\demo\\link: a link (junction or symlink).",
    nextStep: "Run the cleanup check on a folder or file without them."
  },
  {
    source: "new hangar-api format_validation_issues",
    raw: "Code Hangar didn't start this because 1 file can't be handled safely right now. Nothing changed. C:\\Projects\\demo\\a.txt: the file is gone from its folder.",
    code: "itemsBlocked",
    tone: "refused",
    headline: "1 file can't be handled safely right now.",
    detail: "Nothing was backed up or moved. C:\\Projects\\demo\\a.txt: gone from its folder.",
    nextStep: "Re-scan the project, then press Check again."
  },
  {
    source: "old hangar-api lib.rs:2436 (FileRead)",
    raw: "file read error: Operation Plan has no concrete recoverable file items after revalidation.",
    code: "nothingToMove",
    tone: "refused",
    headline: "There are no files here that Code Hangar can back up and move.",
    detail: "Nothing changed."
  },

  // --- backup chosen for a move ---------------------------------------------------------
  {
    source: "old hangar-api lib.rs:590 (FileRead)",
    raw: "file read error: The chosen backup does not cover C:\\Projects\\demo\\a.txt. Create a verified backup of every file before moving.",
    code: "backupDoesNotMatch",
    tone: "refused",
    headline: "The backup doesn't include every file to move.",
    detail: "It's missing C:\\Projects\\demo\\a.txt. Nothing was moved.",
    nextStep: "Back up again, then move."
  },
  {
    source: "old hangar-api lib.rs:595 (FileRead)",
    raw: "file read error: The chosen backup has no identity-bound source stamp for C:\\Projects\\demo\\a.txt. Re-create the backup before moving.",
    code: "backupDoesNotMatch",
    tone: "refused",
    headline: "This backup was made by an older version of Code Hangar.",
    detail: "It can't prove it matches C:\\Projects\\demo\\a.txt. Nothing was moved.",
    nextStep: "Back up again, then move."
  },
  {
    source: "old hangar-api lib.rs:600 (FileRead)",
    raw: "file read error: The chosen backup was created from a different reviewed identity for C:\\Projects\\demo\\a.txt. Re-create the plan and backup before moving.",
    code: "backupDoesNotMatch",
    tone: "refused",
    headline: "This backup was made for an earlier cleanup check.",
    nextStep: "Press Check again, back up again, then move."
  },
  {
    source: "hangar-mutation backup.rs:64 (FileRead)",
    raw: "file read error: backup 7 is not a verified backup",
    code: "backupNotUsable",
    tone: "refused",
    headline: "That backup wasn't finished and checked, so it can't be used.",
    nextStep: "Back up again."
  },

  // --- move results -------------------------------------------------------------------
  {
    source: "old hangar-api lib.rs:652 (FileRead)",
    raw: "file read error: Move is incomplete: 2 failed and 1 skipped item(s). The project remains registered and recovery entries stay visible.",
    code: "moveIncomplete",
    tone: "failed",
    headline: "The move didn't finish: 2 files couldn't be moved and 1 file was skipped.",
    detailIncludes: ["recovery folder", "restore them from Recovery", "The project stays in your lists."],
    nextStep: "Open Recovery to see what moved."
  },
  {
    source: "new hangar-api lib.rs:656",
    raw: "Move is incomplete: 2 files couldn't be moved and 1 was skipped, so the project stays in your lists. Everything that did move is in the recovery folder, and you can restore it from Recovery.",
    code: "moveIncomplete",
    tone: "failed",
    headline: "The move didn't finish: 2 files couldn't be moved and 1 file was skipped.",
    nextStep: "Open Recovery to see what moved."
  },
  {
    source: "new hangar-api cleanup-root proof",
    raw: "The files were moved to the recovery folder, but C:\\Projects\\demo still holds something (keep.txt), so the project stays in your lists.",
    code: "folderNotEmpty",
    tone: "failed",
    headline: "The files moved to the recovery folder, but C:\\Projects\\demo still holds something (keep.txt).",
    detail: "The project stays in your lists."
  },
  {
    source: "old hangar-api lib.rs:2537 (FileRead)",
    raw: "file read error: Cleanup root C:\\Projects\\demo still contains residual content (keep.txt); the project remains registered.",
    code: "folderNotEmpty",
    tone: "failed",
    headline: "The files moved to the recovery folder, but C:\\Projects\\demo isn't empty yet.",
    detail: "The project stays in your lists."
  },
  {
    source: "hangar-mutation quarantine.rs:41 (FileRead)",
    raw: "file read error: refusing to overwrite an occupied holding-area path: D:\\Recovery\\demo\\a.txt",
    code: "destinationNotEmpty",
    tone: "refused",
    headline: "The recovery folder already has a file at D:\\Recovery\\demo\\a.txt.",
    detail: "Code Hangar never overwrites a file that's already there.",
    nextStep: "Choose an empty recovery folder."
  },
  {
    source: "hangar-mutation quarantine.rs:47 (FileRead)",
    raw: "file read error: the holding folder C:\\Projects\\demo\\recovery is inside the folder being emptied",
    code: "recoveryFolderInsideProject",
    tone: "refused",
    headline: "The recovery folder you picked is inside the folder you're moving.",
    nextStep: "Choose a recovery folder outside the project."
  },
  {
    source: "hangar-mutation quarantine.rs:49",
    raw: "reparse-link removal is disabled until links have a faithful reversible journal",
    code: "linkNotMovable",
    tone: "refused",
    headline: "This includes a link (junction or symlink)."
  },
  {
    source: "hangar-mutation quarantine.rs:43",
    raw: "refusing to mutate cloud-backed path C:\\Users\\demo\\OneDrive\\a.txt (cloud_placeholder)",
    code: "onlineOnly",
    tone: "refused",
    headline: "This includes a file synced by a cloud service, such as OneDrive."
  },

  // --- backup ---------------------------------------------------------------------------
  {
    source: "old hangar-api lib.rs:498 (OperationCancelled)",
    raw: "operation cancelled: Backup cancelled. No verified backup was recorded. Partial copies remain in D:\\Backups\\demo - choose an empty folder for the next attempt.",
    code: "backupStopped",
    tone: "stopped",
    headline: "You stopped the backup.",
    detail: "No backup was recorded. Your originals stay where they are. The partial copies left in D:\\Backups\\demo aren't a backup.",
    nextStep: "Choose an empty folder when you back up again."
  },
  {
    source: "new hangar-api lib.rs:498 (OperationCancelled)",
    raw: "operation cancelled: You stopped the backup. Your originals stayed where they are. The partial copies left in D:\\Backups\\demo are not a backup, so choose an empty folder next time.",
    code: "stopped",
    tone: "stopped",
    headline: "You stopped the backup.",
    detail: "Your originals stayed where they are. The partial copies left in D:\\Backups\\demo are not a backup, so choose an empty folder next time.",
    nextStep: null
  },
  {
    source: "hangar-mutation backup.rs:76",
    raw: "backup stopped before it finished; no verified backup was recorded",
    code: "backupStopped",
    tone: "stopped",
    headline: "The backup stopped before it finished.",
    detailIncludes: ["No backup was recorded.", "partial copies, not a backup"]
  },
  {
    source: "hangar-mutation backup.rs:56 (FileRead)",
    raw: "file read error: insufficient destination space: need 5368709120 bytes, 1073741824 available",
    code: "notEnoughSpace",
    tone: "refused",
    headline: "There isn't enough free space for this backup.",
    detail: "It needs about 5.0 GB, and that drive has 1.0 GB free. No backup was recorded.",
    nextStep: "Choose a folder on a drive with more free space."
  },
  {
    source: "hangar-mutation backup.rs:58 (FileRead)",
    raw: "file read error: refusing a large backup on the same disk; choose another disk or override",
    code: "sameDrive",
    tone: "refused",
    headline: "This large backup would be on the same drive as the originals.",
    detailIncludes: ["No backup was recorded."],
    nextStep: "Choose a folder on another drive, or turn on Backup options › Allow a backup folder on the same drive."
  },
  {
    source: "hangar-mutation backup.rs:60 (FileRead)",
    raw: "file read error: checksum mismatch after copying C:\\Projects\\demo\\a.txt",
    code: "copyMismatch",
    tone: "failed",
    headline: "Couldn't back up: a copy didn't match the original (C:\\Projects\\demo\\a.txt).",
    detailIncludes: ["No backup was recorded.", "partial copies, not a backup"]
  },
  {
    source: "hangar-mutation backup.rs:70 (FileRead)",
    raw: "file read error: refusing to overwrite an existing backup target: D:\\Backups\\demo\\a.txt",
    code: "destinationNotEmpty",
    tone: "refused",
    headline: "The backup folder already has a file with the same name.",
    detailIncludes: ["never overwrites", "No backup was recorded."],
    nextStep: "Choose an empty folder."
  },
  {
    source: "hangar-mutation backup.rs:72 + 187 (FileRead)",
    raw: "file read error: backup destination refused: the backup destination is inside the source folder",
    code: "backupFolderRefused",
    tone: "refused",
    headline: "The backup folder you picked is inside the folder you're backing up.",
    nextStep: "Choose a folder outside the project."
  },
  {
    source: "hangar-mutation backup.rs:74 (FileRead)",
    raw: "file read error: refusing to back up through a reparse point: C:\\Projects\\demo\\link",
    code: "linkNotMovable",
    tone: "refused",
    headline: "This includes a link (junction or symlink)."
  },
  {
    source: "hangar-mutation backup.rs:78 (FileRead)",
    raw: "file read error: refusing to back up cloud-backed source: C:\\Users\\demo\\OneDrive\\a.txt",
    code: "onlineOnly",
    tone: "refused",
    headline: "This includes a file synced by a cloud service, such as OneDrive."
  },
  {
    source: "hangar-mutation backup.rs:50 (FileRead) with a Windows error",
    raw: "file read error: backup io error: Access is denied. (os error 5)",
    code: "fileProblem",
    tone: "failed",
    headline: "Couldn't back up: Windows denied access to a file.",
    detailIncludes: ["No backup was recorded.", "partial copies, not a backup"]
  },

  // --- restore ------------------------------------------------------------------------------
  {
    source: "hangar-mutation restore.rs:29 (FileRead)",
    raw: "file read error: restore destination became occupied: C:\\Projects\\demo\\a.txt",
    code: "restoreSpotTaken",
    tone: "refused",
    headline: "A file is already at C:\\Projects\\demo\\a.txt.",
    detail: "Code Hangar never overwrites a file that's already there.",
    nextStep: "Move that file away, or restore to another folder."
  },
  {
    source: "hangar-mutation restore.rs:25 (FileRead)",
    raw: "file read error: quarantine entry 12 is not restorable (status: restored)",
    code: "recoveryItemState",
    tone: "refused",
    headline: "This item was already restored.",
    nextStep: "Refresh Recovery to see where it is now."
  },
  {
    source: "hangar-mutation restore.rs:23",
    raw: "quarantine entry 12 not found",
    code: "recoveryItemMissing",
    tone: "refused",
    headline: "Code Hangar can't find this item in Recovery any more."
  },
  {
    source: "hangar-mutation restore.rs:21",
    raw: "checksum mismatch restoring C:\\Projects\\demo\\a.txt",
    code: "copyMismatch",
    tone: "failed",
    headline: "A restored file didn't match its copy (C:\\Projects\\demo\\a.txt).",
    nextStep: "Refresh Recovery to see where the file is now."
  },

  // --- permanent delete -------------------------------------------------------------------------
  {
    source: "hangar-mutation purge.rs:27",
    raw: "permanent delete refused: quarantine entry 12 has no linked backup",
    code: "permanentDeleteRefused",
    tone: "refused",
    headline: "This file has no backup, so it can't be deleted permanently.",
    detail: "It stays in the recovery folder."
  },
  {
    source: "hangar-mutation final_remove.rs:50",
    raw: "final removal confirmation is invalid or expired",
    code: "permanentDeleteConfirmationExpired",
    tone: "refused",
    headline: "This permanent-delete check is more than 5 minutes old or was already used.",
    detail: "Nothing was deleted.",
    // The dialog is modal and has no check control; Recovery's button reads
    // Refresh, or Check again once the check is more than 5 minutes old.
    nextStep: "Close this, press Refresh in Recovery (or Check again, if it shows that), then try again."
  },
  {
    source: "new hangar-mutation final_remove.rs FinalRemoveError::ConfirmRequired",
    raw: "This permanent-delete check is more than 5 minutes old or was already used, so nothing was deleted. Press Check again.",
    code: "permanentDeleteConfirmationExpired",
    tone: "refused",
    headline: "This permanent-delete check is more than 5 minutes old or was already used.",
    detail: "Nothing was deleted."
  },
  {
    source: "old hangar-mutation final_remove.rs FinalRemoveError::InvalidPreview, checked before anything runs",
    raw: "final removal preview is invalid: preview has expired; rebuild it before confirming",
    code: "permanentDeleteCheckOutdated",
    tone: "refused",
    headline: "The permanent-delete check is out of date.",
    detail: "Nothing was deleted.",
    // The dialog is modal and has no check control; Recovery's button reads
    // Refresh, or Check again once the check is more than 5 minutes old.
    nextStep: "Close this, press Refresh in Recovery (or Check again, if it shows that), then try again."
  },
  {
    source: "old hangar-mutation final_remove.rs FinalRemoveError::InvalidPreview, raised while preparing a group",
    raw: "final removal preview is invalid: held volume id is missing",
    code: "permanentDeleteHalted",
    tone: "failed",
    headline: "Code Hangar couldn't confirm it was safe to go on with this permanent delete.",
    detail: "Files that weren't deleted stay in the recovery folder.",
    nextStep: "Refresh Recovery to see what's still in the recovery folder."
  },
  {
    source: "hangar-mutation final_remove.rs:58 + elevated_transport.rs:95, 3482 (Windows text for os error 1223)",
    raw: "final removal helper failed: elevated-helper launch failed: UAC helper launch was refused or failed: The operation was canceled by the user. (os error 1223)",
    code: "windowsPermissionDeclined",
    tone: "stopped",
    headline: "Windows permission wasn't given.",
    detail: "Files that weren't deleted stay in the recovery folder.",
    nextStep: "Check Recovery to see what's left."
  },
  {
    source: "hangar-mutation final_remove.rs:58 + elevated_transport.rs:91, 1830",
    raw: "final removal helper failed: elevated-helper identity proof failed: elevated process image is not the selected helper object",
    code: "permissionHelperProblem",
    tone: "failed",
    headline: "Couldn't delete permanently: Code Hangar's permission helper couldn't be verified.",
    nextStep: "Reinstall Code Hangar."
  },
  {
    source: "hangar-mutation elevated_transport.rs:97, 1013",
    raw: "elevated-helper transport timed out: waiting for the one-shot helper connection",
    code: "permissionHelperProblem",
    tone: "failed",
    headline: "Couldn't delete permanently: Code Hangar's permission helper didn't respond in time."
  },
  {
    source: "hangar-mutation final_remove.rs:2535 (saved as the batch error)",
    raw: "Stop requested by the caller; every undisposed topology group was preserved.",
    code: "permanentDeleteStopped",
    tone: "stopped",
    headline: "You stopped the permanent delete.",
    detail: "Files that weren't deleted stay in the recovery folder. Files already deleted can't come back."
  },
  {
    source: "hangar-mutation final_remove.rs:2540 (saved as the batch error)",
    raw: "The internal progress observer failed; every undisposed topology group was preserved and the batch requires interruption review.",
    code: "permanentDeleteInterrupted",
    tone: "failed",
    headline: "The permanent delete stopped because of a problem inside Code Hangar.",
    detail: "Files that weren't deleted stay in the recovery folder."
  },
  {
    source: "hangar-mutation final_remove.rs:43 (saved as a group block reason)",
    raw: "The held object has a named, non-default, or otherwise unproved NTFS stream. Code Hangar v0.1.3 requires a file to enumerate exactly ::$DATA and a directory to enumerate zero FileStreamInfo entries.",
    code: "extraWindowsData",
    tone: "refused",
    headline: "This file has hidden extra data, so Code Hangar can't make its safety archive.",
    detail: "It can't be deleted permanently, so it stays in the recovery folder."
  },
  {
    source: "hangar-mutation final_remove.rs:3299 (saved as a batch item error)",
    raw: "topology delete-intent CAS lost authority before filesystem disposition",
    code: "internalCheck",
    tone: "failed",
    headline: "Code Hangar couldn't confirm this step was safe."
  },
  {
    source: "old hangar-api lib.rs:1263",
    raw: "A persisted final-cleanup batch is not coherently terminal (batch=running, operation=executing, unresolvedItems=3). No live same-process worker owns it.",
    code: "permanentDeleteUnconfirmed",
    tone: "unknownOutcome",
    headline: "Code Hangar can't confirm how an earlier permanent delete ended.",
    detail: "Another permanent delete can't start until this is settled.",
    nextStep: "Don't start it again."
  },
  {
    source: "old hangar-api lib.rs:1254",
    raw: "A same-process final-cleanup worker is active.",
    code: "permanentDeleteRunning",
    tone: "info",
    headline: "A permanent delete is running."
  },
  {
    source: "old hangar-api lib.rs:1282",
    raw: "No final-cleanup batch is active or interrupted.",
    code: "permanentDeleteIdle",
    tone: "info",
    headline: "No permanent delete is running or unfinished."
  },
  {
    source: "hangar-mutation recover.rs:1541 (saved as the operation error)",
    raw: "Recovery left at least one permanent-delete item ambiguous.",
    code: "permanentDeleteUnconfirmed",
    tone: "unknownOutcome",
    headline: "Code Hangar can't confirm how an earlier permanent delete ended.",
    nextStep: "Don't start it again."
  },
  {
    source: "hangar-mutation recover.rs:1790",
    raw: "Batch item 4 has contradictory entry/item/held state.",
    code: "permanentDeleteUnconfirmed",
    tone: "unknownOutcome",
    headline: "Code Hangar can't confirm whether a file in an earlier permanent delete was deleted.",
    detail: "It won't mark the file as deleted until it can prove it.",
    nextStep: "Don't start it again."
  },

  // --- unfinished actions and journal messages (saved; frozen RESTORE_* constants) ------------------
  {
    source: "old hangar-api lib.rs:412 (FileRead)",
    raw: "file read error: A previous mutation was interrupted and must be recovered first. Open the Recovery area and resolve it before any new backup, move or delete.",
    code: "unfinishedAction",
    tone: "refused",
    headline: "An earlier action didn't finish.",
    detail: "Backup, move, restore and delete stay off until you choose what to do with it.",
    nextStep: "Decide what to do with the unfinished action first."
  },
  {
    source: "old hangar-api lib.rs:216",
    raw: "Interrupted operation journal entries need a user decision before further disk actions.",
    code: "unfinishedAction",
    tone: "refused",
    headline: "An earlier action didn't finish."
  },
  {
    source: "new hangar-api lib.rs:216",
    raw: "An earlier action didn't finish. Choose what to do with it before Code Hangar changes any more files.",
    code: "unfinishedAction",
    tone: "refused",
    headline: "An earlier action didn't finish."
  },
  {
    source: "old hangar-api lib.rs:214",
    raw: "No interrupted operation journal entries need recovery.",
    code: "nothingUnfinished",
    tone: "info",
    headline: "No earlier action was left unfinished."
  },
  {
    source: "old hangar-api lib.rs:248",
    raw: "Interrupted operations can only be rolled back safely. Resume-in-place is not available.",
    code: "undoOnly",
    tone: "refused",
    headline: "An unfinished action can only be undone.",
    detail: "Code Hangar never continues one."
  },
  {
    source: "old hangar-api lib.rs:264",
    raw: "Rollback completed from the journal.",
    code: "undoDone",
    tone: "info",
    headline: "Undid the unfinished action."
  },
  {
    source: "hangar-mutation recover.rs:31 RESTORE_AMBIGUOUS_ERROR",
    raw: "Recovery could not find either the held copy or the restore destination.",
    code: "restoreUnconfirmed",
    tone: "unknownOutcome",
    headline: "Code Hangar can't confirm how this restore ended.",
    detail: "It found the file neither in the recovery folder nor back in the project.",
    nextStep: "Don't start it again. Look in both folders before you decide what to do."
  },
  {
    source: "hangar-mutation recover.rs:37 RESTORE_AMBIGUOUS_ABANDONED",
    raw: "Recovery could not find either the held copy or the restore destination; the interrupted restore was abandoned so it no longer blocks new operations.",
    code: "restoreUnconfirmed",
    tone: "unknownOutcome",
    headline: "Code Hangar closed an unfinished restore it couldn't confirm.",
    detailIncludes: ["didn't mark it as restored"]
  },
  {
    source: "hangar-mutation recover.rs:40 RESTORE_CONTENT_MISMATCH_ERROR",
    raw: "Recovery found the restore destination, but its content does not match the verified bytes recorded before the restore.",
    code: "restoreContentDiffers",
    tone: "unknownOutcome",
    headline: "The file at the restore location isn't the one Code Hangar moved."
  },
  {
    source: "hangar-mutation recover.rs:43 RESTORE_CONTENT_MISMATCH_RESOLVED",
    raw: "Recovery found the restore destination with different content; the destination was preserved for manual review and the interrupted restore was closed without claiming success.",
    code: "restoreContentDiffers",
    tone: "unknownOutcome",
    headline: "Code Hangar closed an unfinished restore without marking it as done.",
    detailIncludes: ["left it as it is"]
  },
  {
    source: "hangar-mutation recover.rs:46 RESTORE_ZERO_ITEM_MANUAL",
    raw: "Legacy interrupted restore had no committed journal item, so no filesystem mutation could be proven; it was closed without claiming rollback and must be retried manually.",
    code: "restoreNothingToUndo",
    tone: "info",
    headline: "Code Hangar closed an old unfinished restore without undoing anything.",
    nextStep: "If the files aren't back, restore them again from Recovery."
  },
  {
    source: "hangar-mutation recover.rs:49 RESTORE_RESULT_IDENTITY_MISSING",
    raw: "Recovery found a restore destination, but the committed pending item has no durable result identity; all copies were preserved for manual review.",
    code: "restoreUnconfirmed",
    tone: "unknownOutcome",
    headline: "Code Hangar can't confirm this restore.",
    detailIncludes: ["kept every copy"]
  },
  {
    source: "hangar-mutation recover.rs:1825",
    raw: "Recovery refused a legacy path-only move without file identity and hash",
    code: "undoStepRefused",
    tone: "unknownOutcome",
    headline: "Code Hangar didn't undo this step because it couldn't prove it was safe.",
    nextStep: "Don't start it again."
  },
  {
    source: "hangar-mutation recover.rs:1877 (Windows error inside)",
    raw: "Recovery could not prove the original identity: Access is denied. (os error 5)",
    code: "undoStepUnconfirmed",
    tone: "unknownOutcome",
    headline: "Code Hangar couldn't confirm one step of an unfinished action.",
    nextStep: "Don't start it again."
  },

  // --- one-use confirmation and editions -----------------------------------------------------------
  {
    source: "old hangar-api lib.rs:175",
    raw: "A fresh mutation confirmation token is required.",
    code: "confirmationNeeded",
    tone: "refused",
    headline: "This action needs a new confirmation.",
    nextStep: "Start the action again from its button."
  },
  {
    source: "new hangar-api CONFIRMATION_USED_OR_EXPIRED",
    raw: "Code Hangar needs a new one-use confirmation for this action: the last one was already used or has expired. Nothing changed. Start the action again in Code Hangar.",
    code: "confirmationNeeded",
    tone: "refused",
    headline: "This action needs a new confirmation."
  },
  {
    source: "hangar-mutation purge.rs:17",
    raw: "permanent delete requires a valid confirmation token",
    code: "confirmationNeeded",
    tone: "refused",
    headline: "This action needs a new confirmation."
  },
  {
    source: "old hangar-api lib.rs:550",
    raw: "Backup requires a mutation-enabled build.",
    code: "notInThisVersion",
    tone: "refused",
    headline: "This version of Code Hangar doesn't include this."
  },
  {
    source: "src-tauri main.rs:822",
    raw: "Model packs are unavailable in this technical build.",
    code: "notInThisVersion",
    tone: "refused",
    headline: "This version of Code Hangar doesn't include this."
  },
  {
    source: "Tauri runtime (matched by api.ts isMissingCommandError)",
    raw: "command mutation_restore not found",
    code: "notInThisVersion",
    tone: "refused",
    headline: "This version of Code Hangar doesn't include this."
  },

  // --- internal problems and Code Hangar's data file --------------------------------------------------
  {
    source: "old hangar-api lib.rs:244",
    raw: "Inventory/mutation coordination lock is poisoned.",
    code: "internalError",
    tone: "failed",
    headline: "Code Hangar hit an internal problem.",
    nextStep: "Restart Code Hangar, then try again."
  },
  {
    source: "old hangar-db lib.rs:83 DbError::MutexPoisoned",
    raw: "database mutex poisoned",
    code: "internalError",
    tone: "failed",
    headline: "Code Hangar hit an internal problem."
  },
  {
    source: "hangar-jobs lib.rs:82",
    raw: "job cancel mutex poisoned",
    code: "internalError",
    tone: "failed",
    headline: "Code Hangar hit an internal problem."
  },
  {
    source: "hangar-db DbError::Sqlite (SQLite's own text)",
    raw: "sqlite error: database is locked",
    code: "dataFileBusy",
    tone: "failed",
    headline: "Code Hangar's data file is busy.",
    nextStep: "Wait a moment, then try again."
  },
  {
    source: "hangar-db DbError::Sqlite (SQLite's own text)",
    raw: "sqlite error: database or disk is full",
    code: "dataFileFull",
    tone: "failed",
    headline: "The drive with Code Hangar's data file is full."
  },
  {
    source: "hangar-db DbError::Sqlite (rusqlite's own text)",
    raw: "sqlite error: Query returned no rows",
    code: "dataFile",
    tone: "failed",
    headline: "Code Hangar couldn't read or save its own list."
  },
  {
    source: "hangar-db lib.rs:6647 (FileRead)",
    raw: "file read error: Windows DPAPI failed to unprotect database key material.",
    code: "dataFileKey",
    tone: "failed",
    headline: "Windows couldn't unlock the key to Code Hangar's data file."
  },

  // --- scans ---------------------------------------------------------------------------------------
  {
    source: "hangar-jobs lib.rs:476",
    raw: "Scan cancelled. Partial inventory remains incomplete.",
    code: "scanStopped",
    tone: "stopped",
    headline: "You stopped the scan.",
    detail: "It keeps what it already read, so sizes and counts may be higher than shown."
  },
  {
    source: "new hangar-jobs lib.rs:476",
    raw: "You stopped the scan. What was already read is kept, and those folders count as not fully scanned.",
    code: "scanStopped",
    tone: "stopped",
    headline: "You stopped the scan."
  },
  {
    source: "new hangar-jobs lib.rs:431",
    raw: "Stopping the scan… What it already read is kept.",
    code: "scanStopping",
    tone: "stopped",
    headline: "Stopping the scan…"
  },
  {
    source: "hangar-jobs lib.rs:431",
    raw: "Stop requested. Scanner will stop at the next safe point.",
    code: "scanStopping",
    tone: "stopped",
    headline: "Stopping the scan…"
  },
  {
    source: "hangar-api lib.rs:11359 (frozen sentinel)",
    raw: "Scan root no longer active.",
    code: "scanFolderInactive",
    tone: "stopped",
    headline: "This project folder was paused or removed, so its scan stopped."
  },
  {
    source: "hangar-db / hangar-api Cancelled sentinel (FileRead)",
    raw: "file read error: Cancelled",
    code: "stopped",
    tone: "stopped",
    headline: "Stopped before it finished."
  },
  {
    source: "hangar-fs lib.rs:242 (frozen, saved per file)",
    raw: "Scan item limit reached",
    code: "notFullyScanned",
    tone: "info",
    headline: "Not fully scanned: this scan reached its limit on how many files it reads.",
    detail: "Sizes and counts here may be higher than shown."
  },
  {
    source: "hangar-fs lib.rs:306 (frozen, saved per file)",
    raw: "Directory item limit reached",
    code: "notFullyScanned",
    tone: "info",
    headline: "Not fully scanned: this folder has more items than one scan reads."
  },

  // --- removing a project from AI apps' lists ------------------------------------------------------
  {
    source: "src-tauri main.rs:2451 (warning from app_removal.rs:1306 + hangar-appconfig lib.rs:404)",
    raw: "Removed and recorded 2 change(s); some apps could not be updated: Cursor: C:\\Users\\demo\\AppData\\Roaming\\Cursor\\User\\settings.json could not be parsed and was left untouched: expected value at line 1 column 1. What was removed is recoverable from Recover.",
    code: "appListsPartlyUpdated",
    tone: "failed",
    headline: "Some AI apps' project lists couldn't be updated.",
    detail: "Code Hangar removed 2 entries from the others and kept a copy of each. You can restore them from Recovery."
  }
];

// Families whose reason is already written for people: the opening changes,
// the backend's reason and instruction are kept word for word.
const KEPT_REASON_ROWS: Row[] = [
  {
    source: "hangar-api edit_snapshot.rs:495",
    raw: "Not saved: the file changed on disk. Reload it before applying this edit.",
    code: "notSaved",
    tone: "refused",
    headline: "Not saved: the file changed since you opened it.",
    nextStep: "Reload the file before you save this change."
  },
  {
    source: "hangar-api edit_snapshot.rs:489",
    raw: "Not saved: the file changed while its pre-edit identity was being proven. Reload it before applying this edit.",
    code: "notSaved",
    tone: "refused",
    headline: "Not saved: the file changed since you opened it."
  },
  {
    source: "hangar-api lib.rs:6479 (contract fragment 'draft changed after review')",
    raw: "Not saved: the draft changed after review. Review the current draft again.",
    code: "notSaved",
    tone: "refused",
    headline: "Not saved: your changes were edited after you reviewed them.",
    nextStep: "Review the changes again, then save."
  },
  {
    source: "hangar-api edit_snapshot.rs:541",
    raw: "Not saved: the pre-edit snapshot was not verified.",
    code: "notSaved",
    tone: "refused",
    headline: "Not saved: Code Hangar couldn't keep a previous version first.",
    detail: "It never changes a file without keeping one, so the file is unchanged."
  },
  {
    source: "hangar-api edit_snapshot.rs:500",
    raw: "Not saved: the new content is identical to the file on disk.",
    code: "nothingToSave",
    tone: "info",
    headline: "Nothing to save: the file already has this content."
  },
  {
    source: "hangar-api value_edit.rs:148",
    raw: "Not saved: the file changed on disk. Reload Values before trying again.",
    code: "notSaved",
    tone: "refused",
    headline: "Not saved: the file changed on disk.",
    nextStep: "Reload Values before trying again."
  },
  {
    source: "hangar-api value_edit.rs:198",
    raw: "Not saved: enter a valid JSON number.",
    code: "notSaved",
    tone: "refused",
    headline: "Not saved: enter a valid JSON number.",
    nextStep: null
  },
  {
    source: "hangar-api ai_assist.rs:1363",
    raw: "Not sent: that file no longer exists. Nothing left your machine.",
    code: "notSent",
    tone: "refused",
    headline: "Not sent: nothing left this PC.",
    detail: "That file no longer exists.",
    nextStep: null
  },
  {
    source: "hangar-api ai_assist.rs:1863",
    raw: "Not sent: that text appears more than once. Select a slightly larger unique passage so Code Hangar cannot change the wrong place.",
    code: "notSent",
    tone: "refused",
    headline: "Not sent: nothing left this PC.",
    detail: "That text appears more than once.",
    nextStep: "Select a slightly larger unique passage so Code Hangar cannot change the wrong place."
  },
  {
    source: "hangar-api lib.rs:6402",
    raw: "Not sent: the file is no longer available on disk.",
    code: "notSent",
    tone: "refused",
    headline: "Not sent: nothing left this PC.",
    detail: "The file is no longer available on disk."
  },
  {
    source: "hangar-api value_edit.rs:95",
    raw: "Values unavailable: this file is not UTF-8 text.",
    code: "valuesUnavailable",
    tone: "refused",
    headline: "Can't show editable values: this file is not UTF-8 text."
  },
  {
    source: "hangar-api edit_review.rs:47",
    raw: "Change review unavailable: the project is no longer registered.",
    code: "changesUnavailable",
    tone: "refused",
    headline: "Can't show the changes: the project is no longer registered."
  },
  {
    source: "hangar-api controlled_checks.rs:581",
    raw: "Project checks unavailable: the registered project root is not a folder.",
    code: "projectTestsUnavailable",
    tone: "refused",
    headline: "Can't run project tests: the registered project root is not a folder."
  }
];

// The current Rust Displays, as format strings. The contract test below reads
// each one live from its crate, so a Rust rewording fails here until this
// presenter learns it. Placeholders are filled in order from `values`.
interface CurrentDisplay extends Omit<Row, "raw" | "source"> {
  file: string;
  format: string;
  values?: string[];
}

const A_TXT = "C:\\Projects\\demo\\a.txt";
const ACCESS_DENIED = "Access is denied. (os error 5)";
const DB_LOCKED = "database is locked";
const BACKUP_RS = "crates/hangar-mutation/src/backup.rs";
const QUARANTINE_RS = "crates/hangar-mutation/src/quarantine.rs";
const RESTORE_RS = "crates/hangar-mutation/src/restore.rs";
const PURGE_RS = "crates/hangar-mutation/src/purge.rs";
const FINAL_REMOVE_RS = "crates/hangar-mutation/src/final_remove.rs";
const RECOVER_RS = "crates/hangar-mutation/src/recover.rs";
const BOUND_FS_RS = "crates/hangar-mutation/src/bound_fs.rs";
const API_RS = "crates/hangar-api/src/lib.rs";
const NO_BACKUP_DETAIL = "No backup was recorded. Your originals stay where they are. Any files already copied are partial copies, not a backup.";
const ONE_DRIVE_ONLY = "Code Hangar moves files only within one drive for now. A move to another drive would make new copies without some Windows details, such as permissions. A restore couldn't bring those back.";
const UNFINISHED_STEP: Pick<CurrentDisplay, "code" | "tone" | "headline" | "detail" | "nextStep"> = {
  code: "undoStepUnconfirmed",
  tone: "unknownOutcome",
  headline: "Code Hangar couldn't confirm one step of an unfinished action.",
  detail: "The action stays unfinished until Code Hangar can confirm it.",
  nextStep: "Don't start it again."
};

const CURRENT_DISPLAYS: CurrentDisplay[] = [
  // BackupError
  {
    file: BACKUP_RS,
    format: "A file couldn't be read or copied ({0}).",
    values: [ACCESS_DENIED],
    code: "fileProblem",
    tone: "failed",
    headline: "Couldn't back up: Windows denied access to a file.",
    detail: NO_BACKUP_DETAIL,
    nextStep: "Try again, or choose another folder."
  },
  {
    file: BACKUP_RS,
    format: "Code Hangar couldn't record the backup ({0}). Your originals stay where they are.",
    values: [DB_LOCKED],
    code: "recordProblem",
    tone: "failed",
    headline: "Couldn't back up: Code Hangar couldn't save its record of this backup.",
    detail: "No backup was recorded. Your originals stay where they are. Any files already copied aren't a backup."
  },
  {
    file: BACKUP_RS,
    format: "Code Hangar couldn't write the backup's list of files ({0}). Your originals stay where they are.",
    values: ["key must be a string at line 1 column 2"],
    code: "recordProblem",
    tone: "failed",
    headline: "Couldn't back up: Code Hangar couldn't write the backup's list of files."
  },
  {
    file: BACKUP_RS,
    format: "Not enough free space for this backup: it needs about {} and that drive has {} free. Nothing was copied. Choose a folder on a drive with more space.",
    values: ["5.0 GB", "1.0 GB"],
    code: "notEnoughSpace",
    tone: "refused",
    headline: "There isn't enough free space for this backup.",
    detail: "It needs about 5.0 GB, and that drive has 1.0 GB free. No backup was recorded.",
    nextStep: "Choose a folder on a drive with more free space."
  },
  {
    file: BACKUP_RS,
    format: "This backup is large and would be on the same drive as the originals, so one drive failure could lose both. Nothing was copied. Choose a folder on another drive, or allow a backup on the same drive in Backup options.",
    code: "sameDrive",
    tone: "refused",
    headline: "This large backup would be on the same drive as the originals.",
    nextStep: "Choose a folder on another drive, or turn on Backup options › Allow a backup folder on the same drive."
  },
  {
    // The same refusal while approving a connected app's request in Settings:
    // that form has no same-drive switch, so it never names Backup options.
    file: API_RS,
    format: "This backup is large and would be on the same drive as the originals, so one drive failure could lose both. Nothing was copied. Choose a backup folder on another drive, then press Approve action again.",
    code: "sameDrive",
    tone: "refused",
    headline: "This large backup would be on the same drive as the originals.",
    nextStep: "Choose a backup folder on another drive, then press Approve action again."
  },
  // Saved, then something went wrong (edit_snapshot.rs): the file on disk was
  // already replaced, so none of these may read "Couldn't save".
  {
    file: "crates/hangar-api/src/edit_snapshot.rs",
    format: "The file was saved, but Code Hangar couldn't check it afterwards ({error}).",
    values: [ACCESS_DENIED],
    code: "savedUnchecked",
    tone: "unknownOutcome",
    headline: "Saved, but Code Hangar couldn't check the result.",
    detail: "Code Hangar couldn't read the file back (Windows denied access to a file) to confirm it holds your text.",
    nextStep: "The previous version is still kept, so you can restore it from Previous versions."
  },
  {
    file: "crates/hangar-api/src/edit_snapshot.rs",
    format: "The saved file doesn't match what you asked for. The previous version is still kept, so you can restore it from the file's previous versions.",
    code: "savedMismatch",
    tone: "unknownOutcome",
    headline: "Saved, but the file doesn't match what you asked for.",
    nextStep: "The previous version is still kept, so you can restore it from Previous versions."
  },
  {
    file: "crates/hangar-api/src/edit_snapshot.rs",
    format: "The file was saved, but Code Hangar couldn't finish recording its previous version ({error}). The previous version is still kept.",
    values: [DB_LOCKED],
    code: "savedUnrecorded",
    tone: "info",
    headline: "Saved, but Code Hangar couldn't finish recording the previous version.",
    detail: "The file holds exactly your text.",
    nextStep: "The previous version is still kept, so you can restore it from Previous versions."
  },
  {
    // A restore that replaced the file and then couldn't note the restore time:
    // it must read as saved (never "Couldn't restore"), with the undo still there.
    file: "crates/hangar-api/src/edit_snapshot.rs",
    format: "The file was saved, but Code Hangar couldn't finish recording the restore ({error}). {retained}",
    values: [DB_LOCKED, "The version it replaced was saved first, so you can still undo this restore."],
    code: "savedWithProblem",
    tone: "info",
    headline: "Saved, but Code Hangar couldn't finish recording the restore (database is locked).",
    detail: "The version it replaced was saved first, so you can still undo this restore."
  },
  {
    file: API_RS,
    format: "The change was saved, but Code Hangar couldn't clear the pending suggestion.",
    code: "savedWithProblem",
    tone: "info",
    headline: "Saved, but Code Hangar couldn't clear the pending suggestion."
  },
  {
    file: BACKUP_RS,
    format: "The copy of {path} didn't match the original when checked. Your originals stay where they are.",
    values: [A_TXT],
    code: "copyMismatch",
    tone: "failed",
    headline: "Couldn't back up: a copy didn't match the original (C:\\Projects\\demo\\a.txt).",
    detail: NO_BACKUP_DETAIL
  },
  {
    file: BACKUP_RS,
    format: "Code Hangar can't find backup #{0}. Back up again.",
    values: ["7"],
    code: "backupNotUsable",
    tone: "refused",
    headline: "Code Hangar can't find that backup.",
    nextStep: "Back up again."
  },
  {
    file: BACKUP_RS,
    format: "Backup #{0} wasn't fully checked, so it can't be used. Back up again.",
    values: ["7"],
    code: "backupNotUsable",
    tone: "refused",
    headline: "That backup wasn't finished and checked, so it can't be used."
  },
  {
    file: BACKUP_RS,
    format: "The backup's list of files is missing or can't be read ({0}). Back up again.",
    values: ["D:\\Backups\\demo\\manifest.json: The system cannot find the file specified. (os error 2)"],
    code: "backupNotUsable",
    tone: "refused",
    headline: "The backup's list of files is missing or can't be read."
  },
  {
    file: BACKUP_RS,
    format: "The backup doesn't include {0}.",
    values: [A_TXT],
    code: "backupNotUsable",
    tone: "refused",
    headline: "The backup doesn't include C:\\Projects\\demo\\a.txt.",
    detail: null,
    nextStep: "Back up again."
  },
  {
    file: BACKUP_RS,
    format: "The backup copy of {path} can't be used: {reason}.",
    values: [A_TXT, "its contents changed after the backup was checked"],
    code: "backupNotUsable",
    tone: "refused",
    headline: "The backup copy of C:\\Projects\\demo\\a.txt can't be used.",
    detail: "Its contents changed after the backup was checked.",
    nextStep: "Back up again."
  },
  {
    // The move wraps the same text: binding the backup copies runs before any file moves.
    file: API_RS,
    format: "{err} Nothing was moved. Back up again, then move.",
    values: ["The backup copy of C:\\Projects\\demo\\a.txt can't be used: Code Hangar couldn't open it (Access is denied. (os error 5))."],
    code: "backupNotUsable",
    tone: "refused",
    headline: "The backup copy of C:\\Projects\\demo\\a.txt can't be used.",
    detail: "Code Hangar couldn't open it. Nothing was moved.",
    nextStep: "Back up again, then move."
  },
  {
    file: BACKUP_RS,
    format: "Code Hangar won't back up a file whose path isn't safe: {0}",
    values: ["..\\a.txt"],
    code: "refusedForSafety",
    tone: "refused",
    headline: "Code Hangar couldn't confirm this step was safe."
  },
  {
    file: BACKUP_RS,
    format: "The backup folder already has a file at {0}, and Code Hangar never overwrites. Choose an empty folder.",
    values: ["D:\\Backups\\demo\\a.txt"],
    code: "destinationNotEmpty",
    tone: "refused",
    headline: "The backup folder already has a file with the same name.",
    nextStep: "Choose an empty folder."
  },
  {
    file: BACKUP_RS,
    format: "Code Hangar can't use that backup folder: {0}. Choose another folder.",
    values: ["D:\\Secrets is a protected or private location"],
    code: "backupFolderRefused",
    tone: "refused",
    headline: "The backup folder is in a protected or private place.",
    detail: "No backup was recorded.",
    nextStep: "Choose another folder."
  },
  {
    file: BACKUP_RS,
    format: "Code Hangar can't use that backup folder: {0}. Choose another folder.",
    values: ["it's inside the folder you're backing up"],
    code: "backupFolderRefused",
    tone: "refused",
    headline: "The backup folder you picked is inside the folder you're backing up.",
    nextStep: "Choose a folder outside the project."
  },
  {
    file: BACKUP_RS,
    format: "Code Hangar can't use that backup folder: {0}. Choose another folder.",
    values: ["Code Hangar can't check the free space on that drive"],
    code: "backupFolderRefused",
    tone: "refused",
    headline: "Code Hangar can't check the free space on that drive.",
    nextStep: "Choose a folder on another drive."
  },
  {
    file: BACKUP_RS,
    format: "Code Hangar can't use that backup folder: {0}. Choose another folder.",
    values: [
      "D:\\Backups\\demo already holds a backup made earlier (its list of files, D:\\Backups\\demo\\manifest.json, is there), and one folder holds one backup. Nothing was copied"
    ],
    code: "backupFolderRefused",
    tone: "refused",
    headline: "The backup folder already holds a backup made earlier, and one folder holds one backup.",
    detail: "Nothing was copied. No backup was recorded.",
    nextStep: "Choose an empty folder."
  },
  {
    file: BACKUP_RS,
    format: "Code Hangar won't back up through a link or junction: {0}",
    values: ["C:\\Projects\\demo\\link"],
    code: "linkNotMovable",
    tone: "refused",
    headline: "This includes a link (junction or symlink)."
  },
  {
    file: BACKUP_RS,
    format: "The backup stopped before it finished, so there is no backup. Partial copies may be left in the backup folder.",
    code: "backupStopped",
    tone: "stopped",
    headline: "The backup stopped before it finished.",
    detail: NO_BACKUP_DETAIL
  },
  {
    file: BACKUP_RS,
    format: "Code Hangar won't back up a file synced by a cloud service such as OneDrive: {0}",
    values: [A_TXT],
    code: "onlineOnly",
    tone: "refused",
    headline: "This includes a file synced by a cloud service, such as OneDrive."
  },

  // QuarantineError (the move to a recovery folder)
  {
    file: QUARANTINE_RS,
    format: "A file couldn't be moved ({0}).",
    values: [ACCESS_DENIED],
    code: "moveStopped",
    tone: "failed",
    headline: "The move stopped before it finished: Windows denied access to a file.",
    detail: "Some files may already be in the recovery folder.",
    nextStep: "Open Recovery to see which files moved."
  },
  {
    file: QUARANTINE_RS,
    format: "Code Hangar couldn't record the move to the recovery folder ({0}).",
    values: [DB_LOCKED],
    code: "moveStopped",
    tone: "failed",
    headline: "The move stopped before it finished: Code Hangar couldn't save its record of the move.",
    detail: "Some files may already be in the recovery folder.",
    nextStep: "Restart Code Hangar. It checks for unfinished actions when it starts. Then open Recovery to see which files moved."
  },
  {
    file: QUARANTINE_RS,
    format: "The copy of {path} in the recovery folder didn't match the original when checked.",
    values: [A_TXT],
    code: "moveStopped",
    tone: "failed",
    headline: "The move stopped before it finished: a moved file didn't match the original (C:\\Projects\\demo\\a.txt)."
  },
  {
    file: QUARANTINE_RS,
    format: "The recovery folder already has a file at {path}, and Code Hangar never overwrites.",
    values: ["D:\\Recovery\\demo\\a.txt"],
    code: "destinationNotEmpty",
    tone: "refused",
    headline: "The recovery folder already has a file at D:\\Recovery\\demo\\a.txt.",
    detail: "Code Hangar never overwrites a file that's already there."
  },
  {
    file: QUARANTINE_RS,
    format: "Code Hangar won't move a file synced by a cloud service such as OneDrive: {path}",
    values: [A_TXT],
    code: "onlineOnly",
    tone: "refused",
    headline: "This includes a file synced by a cloud service, such as OneDrive."
  },
  {
    file: QUARANTINE_RS,
    format: "Code Hangar won't move a link or junction: {path}",
    values: ["C:\\Projects\\demo\\link"],
    code: "linkNotMovable",
    tone: "refused",
    headline: "This includes a link (junction or symlink)."
  },
  {
    file: QUARANTINE_RS,
    format: "The recovery folder {path} is inside the folder being emptied. Choose a recovery folder somewhere else.",
    values: ["C:\\Projects\\demo\\recovery"],
    code: "recoveryFolderInsideProject",
    tone: "refused",
    headline: "The recovery folder you picked is inside the folder you're moving.",
    detail: "Nothing was moved."
  },
  {
    file: QUARANTINE_RS,
    format: "Code Hangar can't move links (junctions or symlinks) in a way it could undo yet.",
    code: "linkNotMovable",
    tone: "refused",
    headline: "This includes a link (junction or symlink)."
  },

  // RestoreError
  {
    file: RESTORE_RS,
    format: "A file couldn't be restored ({0}).",
    values: ["The process cannot access the file because it is being used by another process. (os error 32)"],
    code: "fileProblem",
    tone: "failed",
    headline: "Couldn't restore: a file is in use by another program.",
    nextStep: "Refresh Recovery to see where the file is now."
  },
  {
    file: RESTORE_RS,
    format: "Code Hangar couldn't record the restore ({0}).",
    values: [DB_LOCKED],
    code: "recordProblem",
    tone: "failed",
    headline: "Couldn't restore: Code Hangar couldn't save its record of this restore.",
    nextStep: "Restart Code Hangar. It checks for unfinished actions when it starts. Then refresh Recovery to see where the file is now."
  },
  {
    file: RESTORE_RS,
    format: "The restored copy of {path} didn't match when checked.",
    values: [A_TXT],
    code: "copyMismatch",
    tone: "failed",
    headline: "A restored file didn't match its copy (C:\\Projects\\demo\\a.txt).",
    nextStep: "Refresh Recovery to see where the file is now."
  },
  {
    file: RESTORE_RS,
    format: "Code Hangar has no item #{0} in a recovery folder.",
    values: ["12"],
    code: "recoveryItemMissing",
    tone: "refused",
    headline: "Code Hangar can't find this item in Recovery any more."
  },
  {
    file: RESTORE_RS,
    format: "Item #{0} can't be restored right now (its state is {1}). Refresh Recovery to see where it is.",
    values: ["12", "permanently_deleted"],
    code: "recoveryItemState",
    tone: "refused",
    headline: "This item was already deleted permanently.",
    nextStep: "Refresh Recovery to see the current list."
  },
  {
    file: RESTORE_RS,
    format: "Code Hangar won't restore into a protected or private location: {0}",
    values: ["C:\\Users\\demo\\.ssh\\id_ed25519"],
    code: "restoreSpotProtected",
    tone: "refused",
    headline: "The original location is a protected or private place.",
    detail: "Nothing was restored."
  },
  {
    file: RESTORE_RS,
    format: "Something is already at {path}, and Code Hangar never overwrites. Nothing was restored there.",
    values: [A_TXT],
    code: "restoreSpotTaken",
    tone: "refused",
    headline: "A file is already at C:\\Projects\\demo\\a.txt.",
    detail: "Code Hangar never overwrites a file that's already there.",
    nextStep: "Move that file away, or restore to another folder."
  },
  {
    file: RESTORE_RS,
    format: "The copy in the recovery folder is synced by a cloud service, so Code Hangar won't move it back: {0}",
    values: ["D:\\Recovery\\demo\\a.txt"],
    code: "onlineOnly",
    tone: "refused",
    headline: "This includes a file synced by a cloud service, such as OneDrive."
  },
  {
    file: RESTORE_RS,
    format: "The copy in the recovery folder is a link, so Code Hangar won't follow it: {0}",
    values: ["D:\\Recovery\\demo\\link"],
    code: "linkNotMovable",
    tone: "refused",
    headline: "This includes a link (junction or symlink)."
  },

  // PurgeError (the old one-file permanent delete)
  {
    file: PURGE_RS,
    format: "A permanent delete needs a fresh confirmation. Nothing was deleted.",
    code: "confirmationNeeded",
    tone: "refused",
    headline: "This action needs a new confirmation."
  },
  {
    file: PURGE_RS,
    format: "A file couldn't be deleted ({0}).",
    values: [ACCESS_DENIED],
    code: "fileProblem",
    tone: "failed",
    headline: "Couldn't delete permanently: Windows denied access to a file.",
    detail: "Files that weren't deleted stay in the recovery folder.",
    nextStep: "Check Recovery to see what's left."
  },
  {
    file: PURGE_RS,
    format: "Code Hangar couldn't record the permanent delete ({0}).",
    values: [DB_LOCKED],
    code: "recordProblem",
    tone: "failed",
    headline: "Couldn't delete permanently: Code Hangar couldn't save its record of this permanent delete.",
    detail: "Files that weren't deleted stay in the recovery folder."
  },
  {
    file: PURGE_RS,
    format: "Item #{0} can't be deleted permanently right now (its state is {1}). Nothing was deleted.",
    values: ["12", "restored"],
    code: "recoveryItemState",
    tone: "refused",
    headline: "This item was already restored.",
    detail: "Nothing was deleted."
  },
  {
    file: PURGE_RS,
    format: "Code Hangar didn't delete item #{0} permanently: it has no backup linked to it.",
    values: ["12"],
    code: "permanentDeleteRefused",
    tone: "refused",
    headline: "This file has no backup, so it can't be deleted permanently."
  },
  {
    file: PURGE_RS,
    format: "Code Hangar didn't delete item #{0} permanently: its backup can't be used ({1}).",
    values: ["12", "Backup #7 wasn't fully checked, so it can't be used. Back up again."],
    code: "permanentDeleteRefused",
    tone: "refused",
    headline: "This file's backup can't be used, so it can't be deleted permanently."
  },
  {
    file: PURGE_RS,
    format: "Code Hangar didn't delete it permanently: the copy is synced by a cloud service: {0}",
    values: ["D:\\Recovery\\demo\\a.txt"],
    code: "onlineOnly",
    tone: "refused",
    headline: "This includes a file synced by a cloud service, such as OneDrive."
  },
  {
    file: PURGE_RS,
    format: "Code Hangar didn't delete it permanently: the copy is a link: {0}",
    values: ["D:\\Recovery\\demo\\link"],
    code: "linkNotMovable",
    tone: "refused",
    headline: "This includes a link (junction or symlink)."
  },

  // FinalRemoveError and the permanent-delete block reason
  {
    file: FINAL_REMOVE_RS,
    format: "Code Hangar can't go ahead with this permanent delete: {0}. Refresh Recovery to see what's still in the recovery folder.",
    values: ["this check is more than 5 minutes old; press Check again"],
    code: "permanentDeleteCheckOutdated",
    tone: "refused",
    headline: "The permanent-delete check is out of date.",
    detail: "Nothing was deleted."
  },
  {
    file: FINAL_REMOVE_RS,
    format: "Code Hangar can't go ahead with this permanent delete: {0}. Refresh Recovery to see what's still in the recovery folder.",
    values: ["held volume id is missing"],
    code: "permanentDeleteHalted",
    tone: "failed",
    headline: "Code Hangar couldn't confirm it was safe to go on with this permanent delete.",
    detail: "Files that weren't deleted stay in the recovery folder.",
    nextStep: "Refresh Recovery to see what's still in the recovery folder."
  },
  {
    file: FINAL_REMOVE_RS,
    format: "This permanent-delete check is more than 5 minutes old or was already used, so nothing was deleted. Press Check again.",
    code: "permanentDeleteConfirmationExpired",
    tone: "refused",
    headline: "This permanent-delete check is more than 5 minutes old or was already used.",
    detail: "Nothing was deleted."
  },
  {
    file: FINAL_REMOVE_RS,
    format: "This file has hidden extra data (an alternate data stream) that Code Hangar can't check, so it won't delete it permanently. It stays in the recovery folder.",
    code: "extraWindowsData",
    tone: "refused",
    headline: "This file has hidden extra data, so Code Hangar can't make its safety archive.",
    detail: "It can't be deleted permanently, so it stays in the recovery folder."
  },

  // hangar-api refusals and results
  {
    file: API_RS,
    format: "The chosen backup doesn't include {source_text}, so nothing was moved. Back up again, then move.",
    values: [A_TXT],
    code: "backupDoesNotMatch",
    tone: "refused",
    headline: "The backup doesn't include every file to move.",
    detail: "It's missing C:\\Projects\\demo\\a.txt. Nothing was moved."
  },
  {
    file: API_RS,
    format: "The chosen backup can't prove it matches {source_text}: it was made by an older version of Code Hangar. Nothing was moved. Back up again, then move.",
    values: [A_TXT],
    code: "backupDoesNotMatch",
    tone: "refused",
    headline: "This backup was made by an older version of Code Hangar."
  },
  {
    file: API_RS,
    format: "The chosen backup was made for an earlier cleanup check of {source_text}, so nothing was moved. Press Check again, back up again, then move.",
    values: [A_TXT],
    code: "backupDoesNotMatch",
    tone: "refused",
    headline: "This backup was made for an earlier cleanup check.",
    nextStep: "Press Check again, back up again, then move."
  },
  {
    file: API_RS,
    format: "Move is incomplete: {} couldn't be moved and {} {} skipped, so the project stays in your lists. Everything that did move is in the recovery folder, and you can restore it from Recovery.",
    values: ["2 files", "1", "was"],
    code: "moveIncomplete",
    tone: "failed",
    headline: "The move didn't finish: 2 files couldn't be moved and 1 file was skipped."
  },
  // Native QA 2026-09-24: a recovery folder on another drive.
  {
    file: API_RS,
    format: "The recovery folder {holding_root} is on a different drive from the files you're moving. Code Hangar moves files only within one drive for now. A move to another drive would make new copies without some Windows details, such as permissions. A restore couldn't bring those back. Nothing was moved. Choose a recovery folder on the same drive as the project.",
    values: ["D:\\CodeHangarQA\\copy-pass-b\\recovery"],
    code: "recoveryFolderOtherDrive",
    tone: "refused",
    headline: "The recovery folder is on a different drive from the project.",
    detail: `${ONE_DRIVE_ONLY} Nothing was moved.`,
    nextStep: "Choose a recovery folder on the same drive as the project."
  },
  // Native QA of build "b" 2026-09-24: Restore to another folder… on another drive.
  {
    file: API_RS,
    format: "The folder {destination_root} is on a different drive from the recovery folder that holds this file. Code Hangar restores files only within one drive for now. A restore to another drive would make a new copy without some Windows details, such as permissions. Nothing was restored. Choose a folder on the same drive as the recovery folder.",
    values: ["D:\\CodeHangarQA\\restore-here"],
    code: "restoreFolderOtherDrive",
    tone: "refused",
    headline: "The folder is on a different drive from the recovery folder.",
    detail: "Code Hangar restores files only within one drive for now. A restore to another drive would make a new copy without some Windows details, such as permissions. Nothing was restored.",
    nextStep: "Choose a folder on the same drive as the recovery folder."
  },
  {
    file: BOUND_FS_RS,
    format: "cross-volume quarantine/restore is disabled until metadata-complete backup exists",
    code: "recoveryFolderOtherDrive",
    tone: "refused",
    headline: "The file would have to move to a different drive.",
    detail: `${ONE_DRIVE_ONLY} This file stayed where it was.`,
    nextStep: "Choose a folder on the same drive as the files."
  },
  {
    file: API_RS,
    format: "Nothing was moved: {} couldn't be moved and {} {} skipped, so the project stays in your lists. Your files are still in the project, so the same backup can be used to try again.{first_reason}",
    values: ["5 files", "0", "were", " Reason for the first file: cross-volume quarantine/restore is disabled until metadata-complete backup exists"],
    code: "moveNothingMoved",
    tone: "failed",
    headline: "Nothing was moved: 5 files couldn't be moved.",
    detail: "The file would have to move to a different drive. Your files are still in the project, nothing is in the recovery folder, and your backup is still ready.",
    nextStep: "Choose a folder on the same drive as the files."
  },
  {
    file: API_RS,
    format: "Nothing was moved: {} couldn't be moved and {} {} skipped, so the project stays in your lists. Your files are still in the project, so the same backup can be used to try again.{first_reason}",
    values: ["1 file", "1", "was", ""],
    code: "moveNothingMoved",
    tone: "failed",
    headline: "Nothing was moved: 1 file couldn't be moved and 1 file was skipped.",
    detail: "Your files are still in the project, nothing is in the recovery folder, and your backup is still ready.",
    nextStep: "Fix what the reason says, then press Move to recovery folder… again."
  },
  {
    file: API_RS,
    format: "The files were moved to the recovery folder, but Code Hangar couldn't check whether {} is now empty ({error}), so the project stays in your lists.",
    values: ["\\\\?\\C:\\Projects\\demo", ACCESS_DENIED],
    code: "folderNotEmpty",
    tone: "failed",
    headline: "The files moved to the recovery folder, but Code Hangar couldn't check whether C:\\Projects\\demo is empty.",
    detail: "The project stays in your lists.",
    nextStep: "Look at what's left in the folder."
  },
  {
    file: API_RS,
    format: "The files were moved to the recovery folder, but {} isn't a plain folder on this PC (it may be a link or a synced cloud folder), so the project stays in your lists.",
    values: ["\\\\?\\C:\\Projects\\demo"],
    code: "folderNotEmpty",
    tone: "failed",
    headline: "The files moved to the recovery folder, but C:\\Projects\\demo isn't a plain folder on this PC.",
    detail: "It may be a link or a synced cloud folder. The project stays in your lists."
  },
  {
    file: API_RS,
    format: "The files were moved to the recovery folder, but Code Hangar couldn't look inside {} ({error}), so the project stays in your lists.",
    values: ["C:\\Projects\\demo", ACCESS_DENIED],
    code: "folderNotEmpty",
    tone: "failed",
    headline: "The files moved to the recovery folder, but Code Hangar couldn't look inside C:\\Projects\\demo."
  },
  {
    file: API_RS,
    format: "The files were moved to the recovery folder, but {} still holds something ({detail}), so the project stays in your lists.",
    values: ["\\\\?\\C:\\Projects\\demo", "\\\\?\\C:\\Projects\\demo\\keep.txt"],
    code: "folderNotEmpty",
    tone: "failed",
    headline: "The files moved to the recovery folder, but C:\\Projects\\demo still holds something (C:\\Projects\\demo\\keep.txt)."
  },
  {
    file: API_RS,
    format: "The files were moved to the recovery folder, but {} changed while Code Hangar was checking that it's empty, so the project stays in your lists.",
    values: ["C:\\Projects\\demo"],
    code: "folderNotEmpty",
    tone: "failed",
    headline: "The files moved to the recovery folder, but C:\\Projects\\demo changed while Code Hangar was checking it."
  },
  {
    file: API_RS,
    format: "An earlier action didn't finish, so Code Hangar didn't start this. Nothing changed. Decide what to do with the unfinished action first.",
    code: "unfinishedAction",
    tone: "refused",
    headline: "An earlier action didn't finish.",
    nextStep: "Decide what to do with the unfinished action first."
  },
  {
    file: API_RS,
    format: "This version of Code Hangar doesn't include backups.",
    code: "notInThisVersion",
    tone: "refused",
    headline: "This version of Code Hangar doesn't include backups."
  },
  {
    file: API_RS,
    format: "Code Hangar can't confirm how an earlier permanent delete ended. Don't start another one. Permanent deletes stay paused until you decide what to do with the unfinished action.",
    code: "unknown",
    tone: "unknownOutcome",
    headline: "Code Hangar can't confirm how an earlier permanent delete ended.",
    detail: "Permanent deletes stay paused until you decide what to do with the unfinished action.",
    nextStep: "Don't start another one."
  },

  // Startup recovery notes saved on an unfinished action (recover.rs)
  {
    file: RECOVER_RS,
    format: "Recovery found a destination for a pending move without a matching same-volume object identity; all copies were preserved for manual review",
    ...UNFINISHED_STEP
  },
  { file: RECOVER_RS, format: "Recovery found a restore item without a destination path", ...UNFINISHED_STEP },
  { file: RECOVER_RS, format: "Recovery found a different file at the purge path; no action was taken", ...UNFINISHED_STEP },
  {
    file: RECOVER_RS,
    format: "Recovery copied the held file back but could not dispose the exact old copy: {error}",
    values: [ACCESS_DENIED],
    ...UNFINISHED_STEP
  },
  { file: RECOVER_RS, format: "Recovery held identity changed: {error}", values: ["file identity changed"], ...UNFINISHED_STEP },

  // bound_fs handle refusals on their own (for example one file's reason in a move)
  {
    file: BOUND_FS_RS,
    format: "mutation refuses offline, recall-on-access, cloud-backed, linked, or unknown reparse handles",
    code: "notPlainFile",
    tone: "refused",
    headline: "A file or folder may be a link or synced by a cloud service."
  },
  {
    file: BOUND_FS_RS,
    format: "archive proof refuses offline, recall-on-access, cloud-backed, linked, or unknown reparse handles",
    code: "notPlainFile",
    tone: "refused",
    headline: "A file or folder may be a link or synced by a cloud service."
  },
  {
    file: BOUND_FS_RS,
    format: "scratch root is reparse, offline, recall-on-access, cloud-backed, or ambiguous",
    code: "notPlainFile",
    tone: "refused",
    headline: "A file or folder may be a link or synced by a cloud service."
  }
];

function fillFormat(format: string, values: string[] = []): string {
  let index = 0;
  return format.replace(/\{[A-Za-z_0-9]*\}/g, () => values[index++] ?? "");
}

const CURRENT_ROWS: Row[] = CURRENT_DISPLAYS.map(({ file, format, values, ...expected }) => ({
  ...expected,
  source: `${file}: ${format}`,
  raw: fillFormat(format, values)
}));

function expectRow(row: Row, message: BackendMessage) {
  expect(message.code, row.source).toBe(row.code);
  expect(message.tone, row.source).toBe(row.tone);
  expect(message.headline, row.source).toBe(row.headline);
  if (row.detail !== undefined) expect(message.detail, row.source).toBe(row.detail);
  for (const fragment of row.detailIncludes ?? []) expect(message.detail ?? "", row.source).toContain(fragment);
  if (row.nextStep !== undefined) expect(message.nextStep, row.source).toBe(row.nextStep);
  expect(message.technical, row.source).toBe(row.raw);
}

// Words the plain parts must never show: plumbing prefixes, engine terms the
// voice guide bans in Simple view, raw units, and old place names.
const BANNED_IN_PLAIN_TEXT = [
  /file read error/i,
  /sqlite/i,
  /operation cancelled/i,
  /\bmutation\b/i,
  /Operation Plan/,
  /quarantine/i,
  /\bholding\b/i,
  /\bheld\b/i,
  /\bjournal\b/i,
  /\btoken\b/i,
  /\binventory\b/i,
  /\bevidence\b/i,
  /\btopology\b/i,
  /\bKiB\b|\bMiB\b|\bGiB\b/,
  /\bRecover\b/,
  /\bpoisoned\b/i,
  /\breparse\b/i,
  /\bcloud-backed\b/i
];

function plainParts(message: BackendMessage): string {
  return [message.headline, message.detail, message.nextStep].filter(Boolean).join(" ");
}

describe("presentBackendMessage: real backend wording, old and new", () => {
  it.each(ROWS.map((row) => [row.source, row] as const))("%s", (_source, row) => {
    expectRow(row, presentBackendMessage(row.raw));
  });

  it.each(KEPT_REASON_ROWS.map((row) => [row.source, row] as const))("keeps the backend's own reason: %s", (_source, row) => {
    expectRow(row, presentBackendMessage(row.raw));
  });

  it.each(CURRENT_ROWS.map((row) => [row.source, row] as const))("current Rust wording: %s", (_source, row) => {
    expectRow(row, presentBackendMessage(row.raw));
  });

  it("never shows plumbing prefixes, engine words or raw units in the plain parts", () => {
    for (const row of [...ROWS, ...CURRENT_ROWS]) {
      const plain = plainParts(presentBackendMessage(row.raw));
      for (const banned of BANNED_IN_PLAIN_TEXT) {
        expect(plain, `${row.source}: ${banned}`).not.toMatch(banned);
      }
    }
  });

  it("never says what failed twice", () => {
    for (const row of [...ROWS, ...CURRENT_ROWS, ...KEPT_REASON_ROWS]) {
      for (const action of [undefined, "back up", "move the files", "restore this file", "delete permanently"]) {
        const message = presentBackendMessage(row.raw, action ? { action } : undefined);
        const doubled = /Couldn't/.test(message.headline) && /Couldn't/.test(message.detail ?? "");
        expect(doubled, `${row.source} (${action}): ${message.headline} | ${message.detail}`).toBe(false);
        expect(message.headline, `${row.source} (${action})`).not.toMatch(/Couldn't [^:]+: couldn't\b/i);
      }
    }
  });

  it("keeps every sentence it writes to 20 words or fewer", () => {
    for (const row of [...ROWS, ...CURRENT_ROWS]) {
      const message = presentBackendMessage(row.raw);
      for (const part of [message.headline, message.detail, message.nextStep]) {
        if (!part) continue;
        for (const piece of part.split(/(?<=[.!?])\s+/)) {
          expect(piece.split(/\s+/).length, `${row.source}: ${piece}`).toBeLessThanOrEqual(20);
        }
      }
    }
  });
});

describe("presentBackendMessage: context and fall-through", () => {
  it("names the action in refusals and failures", () => {
    const message = presentBackendMessage(
      "file read error: Operation Plan is stale. Rebuild the preview before entering mutation mode.",
      { action: "back up" }
    );
    expect(message.headline).toBe("Couldn't back up: files changed since the cleanup check.");
    expect(message.nextStep).toBe("Press Check again, then back up again.");
    expect(presentBackendMessage("file read error: backup io error: Access is denied. (os error 5)", { action: "back up" }).headline)
      .toBe("Couldn't back up: Windows denied access to a file.");
  });

  it("never turns a stop, a partial move or a status into a 'Couldn't' failure", () => {
    const stopped = presentBackendMessage(
      "operation cancelled: Backup cancelled. No verified backup was recorded. Partial copies remain in D:\\Backups\\demo - choose an empty folder for the next attempt.",
      { action: "back up" }
    );
    expect(stopped.tone).toBe("stopped");
    expect(stopped.headline).toBe("You stopped the backup.");
    const partial = presentBackendMessage(
      "file read error: Move is incomplete: 0 failed and 3 skipped item(s). The project remains registered and recovery entries stay visible.",
      { action: "move the files" }
    );
    expect(partial.headline).toBe("The move didn't finish: 3 files were skipped.");
    expect(presentBackendMessage(
      "The files were moved to the recovery folder, but C:\\Projects\\demo still holds something (keep.txt), so the project stays in your lists.",
      { action: "move the files" }
    ).headline).toBe("The files moved to the recovery folder, but C:\\Projects\\demo still holds something (keep.txt).");
    expect(presentBackendMessage("Rollback completed from the journal.", { action: "undo" }).headline).toBe("Undid the unfinished action.");
    // recovery_resolve counts: more than one unfinished action reads as plural.
    expect(presentBackendMessage("Undid the unfinished actions.").headline).toBe("Undid the unfinished actions.");
    expect(presentBackendMessage("Recovery could not find either the held copy or the restore destination.", { action: "restore" }).headline)
      .toBe("Code Hangar can't confirm how this restore ended.");
  });

  it("falls through to the backend's own words when it recognises nothing", () => {
    const status = presentBackendMessage("Scanning local metadata with 8 workers.");
    expect(status.code).toBe("unknown");
    expect(status.headline).toBe("Scanning local metadata with 8 workers.");
    expect(status.detail).toBeNull();
    expect(status.nextStep).toBeNull();
    expect(technicalDetailsAddSomething(status)).toBe(false);

    const plain = presentBackendMessage(
      "Code Hangar hit an internal problem and didn't start this. Nothing changed. Restart Code Hangar, then try again."
    );
    expect(plain.code).toBe("unknown");
    expect(plain.headline).toBe("Code Hangar hit an internal problem and didn't start this.");
    expect(plain.detail).toBe("Nothing changed.");
    expect(plain.nextStep).toBe("Restart Code Hangar, then try again.");
    expect(technicalDetailsAddSomething(plain)).toBe(false);

    // New plain wording from hangar-api: a trailing run of instructions becomes the next step.
    const ended = presentBackendMessage(
      "Code Hangar stopped following the permanent delete because its progress didn't add up. Don't start it again. Refresh Recovery to see how it ended."
    );
    expect(ended.headline).toBe("Code Hangar stopped following the permanent delete because its progress didn't add up.");
    expect(ended.detail).toBeNull();
    expect(ended.nextStep).toBe("Don't start it again. Refresh Recovery to see how it ended.");

    // A statement that starts with a verb is not mistaken for an instruction.
    const finished = presentBackendMessage("Code Hangar has no scan with that reference. Scan finished.");
    expect(finished.nextStep).toBeNull();
    expect(finished.detail).toBe("Scan finished.");
  });

  it("strips the misleading prefix from unknown text but keeps it in the technical details", () => {
    const raw = "file read error: Failed to inspect database header: Access is denied. (os error 5)";
    const message = presentBackendMessage(raw);
    expect(message.code).toBe("unknown");
    expect(message.headline).toBe("Failed to inspect database header: Access is denied. (os error 5)");
    expect(message.technical).toBe(raw);
    expect(technicalDetailsAddSomething(message)).toBe(true);
  });

  it("with an action, unknown text becomes the detail under 'Couldn't …'", () => {
    const message = presentBackendMessage("Scanning local metadata with 8 workers.", { action: "scan" });
    expect(message.headline).toBe("Couldn't scan.");
    expect(message.detail).toBe("Scanning local metadata with 8 workers.");
  });

  it("keeps unknown text that already says what failed as the headline, instead of repeating the action", () => {
    // hangar-api lib.rs comment backup (a Display it doesn't know).
    const comment = presentBackendMessage("Couldn't save the comment's backup (Access is denied. (os error 5)). Nothing changed.", { action: "save" });
    expect(comment.headline).toBe("Couldn't save the comment's backup (Access is denied. (os error 5)).");
    expect(comment.detail).toBe("Nothing changed.");
    // hangar-api INTERNAL_LOCK_ERROR.
    const internal = presentBackendMessage(
      "Code Hangar hit an internal problem and didn't start this. Nothing changed. Restart Code Hangar, then try again.",
      { action: "back up" }
    );
    expect(internal.headline).toBe("Code Hangar hit an internal problem and didn't start this.");
    expect(internal.detail).toBe("Nothing changed.");
    expect(internal.nextStep).toBe("Restart Code Hangar, then try again.");
  });

  it("names the failed action itself when the backend says which one it was", () => {
    // Intermediate wording from the same Rust call sites; the current wording is in CURRENT_DISPLAYS.
    expect(presentBackendMessage("Couldn't back up: Access is denied. (os error 5). Your originals stay where they are.").headline)
      .toBe("Couldn't back up: Windows denied access to a file.");
    expect(presentBackendMessage("Couldn't restore: Access is denied. (os error 5)").headline)
      .toBe("Couldn't restore: Windows denied access to a file.");
    expect(presentBackendMessage("Couldn't delete permanently: Access is denied. (os error 5)").headline)
      .toBe("Couldn't delete permanently: Windows denied access to a file.");
    const move = presentBackendMessage("Couldn't move to the recovery folder: Access is denied. (os error 5)", { action: "move the files" });
    expect(move.headline).toBe("The move stopped before it finished: Windows denied access to a file.");
    expect(move.nextStep).toBe("Open Recovery to see which files moved.");
    // The caller's own words win.
    expect(presentBackendMessage(fillFormat("A file couldn't be copied ({0}). Your originals stay where they are.", [ACCESS_DENIED]), { action: "back up this project" }).headline)
      .toBe("Couldn't back up this project: Windows denied access to a file.");
  });

  it("handles empty text and any thrown value", () => {
    expect(presentBackendMessage("", { action: "restore" }).headline).toBe("Couldn't restore.");
    expect(presentBackendMessage("   ").detail).toBe("Code Hangar got no reason for this.");
    expect(backendErrorText(new Error("quarantine entry 3 not found"))).toBe("quarantine entry 3 not found");
    expect(backendErrorText("database mutex poisoned")).toBe("database mutex poisoned");
    expect(presentBackendError(new Error("database mutex poisoned")).code).toBe("internalError");
    expect(presentBackendError("quarantine entry 3 not found").code).toBe("recoveryItemMissing");
  });

  it("gives one status-bar line with the next step", () => {
    expect(backendMessageLine(presentBackendMessage("sqlite error: database is locked")))
      .toBe("Code Hangar's data file is busy. Wait a moment, then try again.");
  });

  it("writes sizes the way Windows Explorer does", () => {
    expect(plainByteSize(1)).toBe("1 byte");
    expect(plainByteSize(900)).toBe("900 bytes");
    expect(plainByteSize(1536)).toBe("1.5 KB");
    expect(plainByteSize(5 * 1024 ** 3)).toBe("5.0 GB");
    expect(plainByteSize(Number.NaN)).toBe("an unknown amount");
  });
});

describe("presentBackendMessage never claims more safety than the backend proved", () => {
  it("a stopped backup is never called a backup", () => {
    for (const raw of [
      "operation cancelled: Backup cancelled. No verified backup was recorded. Partial copies remain in D:\\Backups\\demo - choose an empty folder for the next attempt.",
      "backup stopped before it finished; no verified backup was recorded",
      "The backup stopped before it finished, so there is no backup. Partial copies may be left in the backup folder."
    ]) {
      const message = presentBackendMessage(raw);
      expect(message.detail).toContain("No backup was recorded.");
      expect(message.detail).toMatch(/aren't a backup|not a backup/);
      expect(plainParts(message)).not.toMatch(/backup done|every copy checked/i);
    }
  });

  it("a partial move says moved files are in the recovery folder, never that they were deleted", () => {
    const message = presentBackendMessage(
      "file read error: Move is incomplete: 2 failed and 1 skipped item(s). The project remains registered and recovery entries stay visible."
    );
    expect(message.detail).toContain("recovery folder");
    expect(plainParts(message)).not.toMatch(/deleted|freed|space/i);
  });

  it("a declined Windows permission or a helper failure never says nothing was deleted", () => {
    for (const raw of [
      "final removal helper failed: elevated-helper launch failed: UAC helper launch was refused or failed: The operation was canceled by the user. (os error 1223)",
      "final removal helper failed: elevated-helper identity proof failed: elevated process image is not the selected helper object",
      "The internal progress observer failed; every undisposed topology group was preserved and the batch requires interruption review."
    ]) {
      const message = presentBackendMessage(raw);
      expect(message.detail).toBe("Files that weren't deleted stay in the recovery folder.");
      expect(plainParts(message)).not.toMatch(/nothing was deleted/i);
    }
  });

  it("a stopped permanent delete says deleted files can't come back", () => {
    expect(presentBackendMessage("Stop requested by the caller; every undisposed topology group was preserved.").detail)
      .toContain("Files already deleted can't come back.");
  });

  it("an unknown outcome always says not to start it again", () => {
    for (const raw of [
      "Recovery could not find either the held copy or the restore destination.",
      "Recovery left at least one permanent-delete item ambiguous.",
      "Batch item 4 has contradictory entry/item/held state.",
      "Recovery refused a legacy path-only move without file identity and hash",
      "Recovery could not prove the original identity: Access is denied. (os error 5)",
      "A persisted final-cleanup batch is not coherently terminal (batch=running, operation=executing, unresolvedItems=3). No live same-process worker owns it.",
      "Recovery found a restore item without a destination path",
      "Recovery found a destination for a pending move without a matching same-volume object identity; all copies were preserved for manual review",
      "Code Hangar can't confirm how an earlier permanent delete ended. Don't start another one. Permanent deletes stay paused until you decide what to do with the unfinished action.",
      "Code Hangar stopped following the permanent delete because its progress didn't add up. Don't start it again. Refresh Recovery to see how it ended."
    ]) {
      for (const context of [undefined, { action: "delete permanently" }]) {
        const message = presentBackendMessage(raw, context);
        expect(message.tone, raw).toBe("unknownOutcome");
        expect(message.headline, raw).not.toMatch(/^Couldn't /);
        expect(message.nextStep ?? "", raw).toMatch(/^Don't start (?:it again|another one)\./);
        expect(plainParts(message), raw).not.toMatch(/\b(?:done|restored|deleted) successfully\b|safe to retry/i);
      }
    }
  });

  it("a move that stopped part-way never reads as if nothing moved", () => {
    for (const raw of [
      fillFormat("A file couldn't be moved ({0}).", [ACCESS_DENIED]),
      fillFormat("Code Hangar couldn't record the move to the recovery folder ({0}).", [DB_LOCKED]),
      "file read error: quarantine io error: Access is denied. (os error 5)",
      "quarantine journal error: database is locked"
    ]) {
      const message = presentBackendMessage(raw, { action: "move the files" });
      expect(message.headline, raw).toMatch(/^The move stopped before it finished: /);
      expect(message.detail, raw).toBe("Some files may already be in the recovery folder.");
      expect(message.nextStep ?? "", raw).toMatch(/\bopen Recovery to see which files moved\.$/i);
      expect(plainParts(message), raw).not.toMatch(/nothing (?:was )?moved|nothing changed/i);
    }
  });

  it("only the reasons checked before a permanent delete runs say nothing was deleted", () => {
    const expired = presentBackendMessage(
      fillFormat("Code Hangar can't go ahead with this permanent delete: {0}. Refresh Recovery to see what's still in the recovery folder.", [
        "nothing from this selection is in a recovery folder any more"
      ])
    );
    expect(expired.detail).toBe("Nothing was deleted.");
    for (const reason of ["held volume id is missing", "archive volume id is missing", "selected item has no content hash"]) {
      for (const raw of [
        `final removal preview is invalid: ${reason}`,
        fillFormat("Code Hangar can't go ahead with this permanent delete: {0}. Refresh Recovery to see what's still in the recovery folder.", [reason])
      ]) {
        const message = presentBackendMessage(raw, { action: "delete permanently" });
        expect(message.detail, raw).toBe("Files that weren't deleted stay in the recovery folder.");
        expect(plainParts(message), raw).not.toMatch(/nothing was deleted/i);
      }
    }
  });

  it("a restore conflict says Code Hangar never overwrites", () => {
    expect(presentBackendMessage("file read error: restore destination became occupied: C:\\Projects\\demo\\a.txt").detail)
      .toBe("Code Hangar never overwrites a file that's already there.");
  });

  it("names which files block a backup and move, and what to do about them", () => {
    // hangar-api format_validation_issues with real per-file reasons from concrete_items_for_plan.
    const raw = [
      "Code Hangar didn't start this because 7 files can't be handled safely right now. Nothing changed.",
      " C:\\Projects\\demo\\link: a link (junction or symlink): Code Hangar can't move links in a way it could undo yet.",
      " C:\\Projects\\demo\\OneDrive\\a.txt: synced by a cloud service such as OneDrive, and Code Hangar never moves those.",
      " C:\\Projects\\demo\\.env: a private or protected file, and you didn't choose to include private files this time.",
      " C:\\Projects\\demo (copy)\\b.txt: Code Hangar can't confirm this is a plain file on this PC (C:\\Projects\\x is a link. (os error 5)).",
      " \\\\?\\C:\\Projects\\demo\\c.txt: the file is gone from its folder.",
      " And 2 more."
    ].join("");
    const message = presentBackendMessage(raw, { action: "back up" });
    expect(message.headline).toBe("Couldn't back up: 7 files can't be handled safely right now.");
    expect(message.detail).toBe(
      "Nothing was backed up or moved. C:\\Projects\\demo\\link: a link (junction or symlink). "
      + "C:\\Projects\\demo\\OneDrive\\a.txt: synced by a cloud service, such as OneDrive. "
      + "C:\\Projects\\demo\\.env: a private or protected file, and including those wasn't allowed. And 4 more."
    );
    // The gone file (5th) can be cleared by a re-scan; the others need a narrower check.
    expect(message.nextStep).toBe(
      "Re-scan the project, then press Check again. If some still can't be handled, run the cleanup check on a folder or file without them."
    );
    expect(message.detail).not.toContain("weren't included this time");

    // A path inside a reason's "(…)" never starts a new file, and the long-path prefix is dropped.
    const two = presentBackendMessage([
      "Code Hangar didn't start this because 2 files can't be handled safely right now. Nothing changed.",
      " C:\\Projects\\demo (copy)\\b.txt: Code Hangar can't confirm this is a plain file on this PC (C:\\Projects\\x is a link. (os error 5)).",
      " \\\\?\\C:\\Projects\\demo\\c.txt: the file is gone from its folder."
    ].join(""));
    expect(two.detail).toBe(
      "Nothing was backed up or moved. C:\\Projects\\demo (copy)\\b.txt: not a plain file on this PC. C:\\Projects\\demo\\c.txt: gone from its folder."
    );
  });

  it("names no single cause for the generic Windows handle refusals, and keeps each action's own limits", () => {
    const bound = readFileSync(new URL("../../../../crates/hangar-mutation/src/bound_fs.rs", import.meta.url), "utf8");
    for (const refusal of [
      "scratch root is reparse, offline, recall-on-access, cloud-backed, or ambiguous",
      "archive proof refuses offline, recall-on-access, cloud-backed, linked, or unknown reparse handles",
      "mutation refuses offline, recall-on-access, cloud-backed, linked, or unknown reparse handles"
    ]) {
      expect(bound).toContain(refusal);
      const deleting = presentBackendMessage(`final removal io failed: ${refusal}`, { action: "delete permanently" });
      expect(deleting.code, refusal).toBe("fileProblem");
      expect(deleting.headline, refusal).toBe("Couldn't delete permanently: a file or folder may be a link or synced by a cloud service.");
      expect(deleting.detail, refusal).toBe("Files that weren't deleted stay in the recovery folder.");
      expect(deleting.nextStep, refusal).toBe("Check Recovery to see what's left.");
      for (const moveText of [fillFormat("A file couldn't be moved ({0}).", [refusal]), `quarantine io error: ${refusal}`]) {
        const moving = presentBackendMessage(moveText);
        expect(moving.code, moveText).toBe("moveStopped");
        expect(moving.nextStep, moveText).toBe("Open Recovery to see which files moved.");
      }
      for (const wrapped of [`final removal io failed: ${refusal}`, `quarantine io error: ${refusal}`, refusal]) {
        expect(plainParts(presentBackendMessage(wrapped)), wrapped).not.toContain("such as OneDrive");
      }
    }
  });

  it("only reads the cancel prefix: no plain part starts with it", () => {
    const message = presentBackendMessage("operation cancelled: Cancelled");
    expect(message.tone).toBe("stopped");
    expect(message.headline.startsWith("operation cancelled: ")).toBe(false);
    expect(message.technical).toBe("operation cancelled: Cancelled");
  });
});

describe("contract strings the presenter matches still exist unchanged in Rust", () => {
  const read = (path: string) => readFileSync(new URL(`../../../../${path}`, import.meta.url), "utf8");

  it("keeps the frozen recovery journal constants", () => {
    const recover = read("crates/hangar-mutation/src/recover.rs");
    for (const constant of [
      "Recovery could not find either the held copy or the restore destination.",
      "Recovery could not find either the held copy or the restore destination; the interrupted restore was abandoned so it no longer blocks new operations.",
      "Recovery found the restore destination, but its content does not match the verified bytes recorded before the restore.",
      "Recovery found the restore destination with different content; the destination was preserved for manual review and the interrupted restore was closed without claiming success.",
      "Legacy interrupted restore had no committed journal item, so no filesystem mutation could be proven; it was closed without claiming rollback and must be retried manually.",
      "Recovery found a restore destination, but the committed pending item has no durable result identity; all copies were preserved for manual review."
    ]) {
      expect(recover).toContain(constant);
      expect(presentBackendMessage(constant).code).not.toBe("unknown");
    }
  });

  it("still finds every current Display it reads (a rewording in Rust must be taught here too)", () => {
    const sources = new Map<string, string>();
    for (const display of CURRENT_DISPLAYS) {
      if (!sources.has(display.file)) sources.set(display.file, read(display.file));
      expect(sources.get(display.file), `${display.file}: ${display.format}`).toContain(display.format);
    }
    // The inner reasons the backup-folder rules tell apart.
    const backup = read(BACKUP_RS);
    expect(backup).toContain("{dest_text} is a protected or private location");
    expect(backup).toContain("it's inside the folder you're backing up");
    expect(backup).toContain("Code Hangar can't check the free space on that drive");
    expect(backup).toContain("{dest_text} already holds a backup made earlier (its list of files, {}, is there), and one folder holds one backup. Nothing was copied");
    // The per-file list the itemsBlocked rule parses.
    const api = read(API_RS);
    expect(api).toContain("\"Code Hangar didn't start this because {} file{} can't be handled safely right now. Nothing changed.\"");
    expect(api).toContain("message.push_str(&format!(\" {}: {}.\", item.path, item.reason));");
    expect(api).toContain("message.push_str(&format!(\" And {} more.\", issues.len() - 5));");
    for (const reason of [
      "a link (junction or symlink): Code Hangar can't move links in a way it could undo yet",
      "synced by a cloud service such as OneDrive, and Code Hangar never moves those",
      "a private or protected file, and you didn't choose to include private files this time",
      "the file is gone from its folder",
      "the file changed since the cleanup check (a different file, size or last-changed date)"
    ]) {
      expect(api, reason).toContain(reason);
    }
    // Reasons a permanent-delete check is refused before anything runs.
    const finalRemove = read(FINAL_REMOVE_RS);
    expect(finalRemove).toContain("\"this check is more than 5 minutes old; press Check again\"");
    expect(finalRemove).toContain("\"nothing from this selection is in a recovery folder any more\"");
  });

  it("keeps the frozen scan markers and error prefixes", () => {
    const fs = read("crates/hangar-fs/src/lib.rs");
    expect(fs).toContain("\"Scan item limit reached\"");
    expect(fs).toContain("\"Directory item limit reached\"");
    const db = read("crates/hangar-db/src/lib.rs");
    expect(db).toContain("#[error(\"file read error: {0}\")]");
    expect(db).toContain("#[error(\"operation cancelled: {0}\")]");
    expect(read("crates/hangar-api/src/lib.rs")).toContain("\"Scan root no longer active.\"");
  });
});

describe("the presenter ships in the Local edition", () => {
  const source = readFileSync(new URL("../backendMessage.ts", import.meta.url), "utf8")
    + readFileSync(new URL("../BackendMessageDetails.tsx", import.meta.url), "utf8");

  it("contains none of the Connector edition's marker phrases", () => {
    for (const phrase of [
      "AI Assist",
      "connected AI apps",
      "Review AI summary request",
      "Explain this",
      "Rewrite this",
      "AI provider",
      "AI app integration",
      "AI Connector",
      "api.typesafe.ai"
    ]) {
      expect(source, phrase).not.toContain(phrase);
    }
  });
});

describe("BackendMessageDetails", () => {
  it("shows the plain parts and keeps the raw text under a closed Technical details toggle", () => {
    const raw = "file read error: Operation Plan is stale. Rebuild the preview before entering mutation mode.";
    const html = renderToStaticMarkup(createElement(BackendMessageDetails, { message: raw, context: { action: "back up" } }));
    expect(html).toContain("Couldn&#x27;t back up: files changed since the cleanup check.");
    expect(html).toContain("Nothing was backed up or moved.");
    expect(html).toContain("Press Check again, then back up again.");
    expect(html).toContain('data-tone="refused"');
    expect(html).toContain('data-code="checkOutdated"');
    expect(html).toContain(">Technical details</summary>");
    expect(html).toContain("can contain local details; review it before copying");
    expect(html).toContain(raw);
    expect(html).not.toMatch(/<details[^>]*\bopen\b/);
    for (const control of html.matchAll(/<(button|input|summary)\b[^>]*>/g)) {
      expect(control[0]).toMatch(/data-help="[^"]{20,}"/);
    }
  });

  it("drops the toggle when the plain parts already say every word", () => {
    const html = renderToStaticMarkup(createElement(BackendMessageDetails, { message: "Scanning local metadata with 8 workers." }));
    expect(html).toContain("Scanning local metadata with 8 workers.");
    expect(html).not.toContain("Technical details");
  });

  it("can hide the toggle and accepts an already presented message", () => {
    const presented = presentBackendMessage("sqlite error: database is locked");
    const html = renderToStaticMarkup(createElement(BackendMessageDetails, { message: presented, showTechnical: false, className: "status-note" }));
    expect(html).toContain('class="backend-message status-note"');
    expect(html).toContain("Code Hangar&#x27;s data file is busy.");
    expect(html).not.toContain("Technical details");
    expect(html).not.toContain("sqlite error");
  });
});

describe("a move that left every file in place keeps the backup ready", () => {
  it("keeps the backup only for refusals that prove no file left the project", () => {
    const keeps = [
      "The recovery folder D:\\Recovery is on a different drive from the files you're moving. Code Hangar moves files only within one drive for now. Nothing was moved.",
      "Nothing was moved: 1,240 files couldn't be moved and 0 were skipped, so the project stays in your lists. Your files are still in the project, so the same backup can be used to try again.",
      "The recovery folder C:\\Projects\\demo\\recovery is inside the folder being emptied. Choose a recovery folder somewhere else."
    ];
    for (const raw of keeps) {
      expect(moveLeftEveryFileInPlace(presentBackendMessage(raw)), raw).toBe(true);
    }
    const clears = [
      "Move is incomplete: 2 files couldn't be moved and 0 were skipped, so the project stays in your lists. Everything that did move is in the recovery folder, and you can restore it from Recovery.",
      "The chosen backup was made for an earlier cleanup check of C:\\a.txt, so nothing was moved. Press Check again, back up again, then move.",
      "A file couldn't be moved (Access is denied. (os error 5))."
    ];
    for (const raw of clears) {
      expect(moveLeftEveryFileInPlace(presentBackendMessage(raw)), raw).toBe(false);
    }
  });

  it("reads a failed count with thousands separators", () => {
    const message = presentBackendMessage("Nothing was moved: 1,240 files couldn't be moved and 0 were skipped, so the project stays in your lists. Your files are still in the project, so the same backup can be used to try again.");
    expect(message.code).toBe("moveNothingMoved");
    expect(message.headline).toBe("Nothing was moved: 1,240 files couldn't be moved.");
  });
});

// QA build "b" 2026-09-24: a failed Codex answer read "Codex reported an error.
// No fallback was used." and hid Codex's own reason. hangar-ai codex_oauth now
// keeps it; the presenter shows it under a plain headline, never behind one.
describe("a Codex failure keeps Codex's own words visible", () => {
  const CODEX_RS = "crates/hangar-ai/src/codex_oauth.rs";
  const REAL = "Codex couldn't answer: The 'example-new-model' model requires a newer version of Codex. Please upgrade to the latest app or CLI and try again. No other AI was asked.";
  const ORIGINAL = "The 'example-new-model' model requires a newer version of Codex. Please upgrade to the latest app or CLI and try again.";

  it("shows a plain headline, then Codex's reason word for word, then that nothing else was asked", () => {
    const message = presentBackendMessage(REAL);
    expect(message.code).toBe("codexCouldNotAnswer");
    expect(message.tone).toBe("failed");
    expect(message.headline).toBe("Codex couldn't answer.");
    expect(message.detail).toBe(`${ORIGINAL} No other AI was asked.`);
    expect(message.nextStep).toBeNull();
    expect(message.reason).toBe(ORIGINAL.replace(/\.$/, ""));
    expect(message.technical).toBe(REAL);
    // A caller's action never replaces the headline or hides the reason.
    const withAction = presentBackendMessage(REAL, { action: "test these settings" });
    expect(withAction.headline).toBe("Codex couldn't answer.");
    expect(withAction.detail).toContain(ORIGINAL);
    expect(backendMessageLine(withAction)).toBe("Codex couldn't answer.");
  });

  it("keeps Codex's diagnostic output only in Technical details", () => {
    const raw = "Codex couldn't answer: the Codex program closed the connection before it replied. No other AI was asked.\nTechnical details: Codex step: initialize. Codex output (last 4 KB): error: unexpected argument '--stdio' found";
    const message = presentBackendMessage(raw);
    expect(message.code).toBe("codexCouldNotAnswer");
    expect(message.headline).toBe("Codex couldn't answer.");
    expect(message.detail).toBe("The Codex program closed the connection before it replied. No other AI was asked.");
    expect(plainParts(message)).not.toContain("Technical details");
    expect(plainParts(message)).not.toContain("--stdio");
    expect(message.technical).toBe(raw);
    expect(technicalDetailsAddSomething(message)).toBe(true);
    const html = renderToStaticMarkup(createElement(BackendMessageDetails, { message: raw, context: { action: "get an answer" } }));
    expect(html).toContain("Codex couldn&#x27;t answer.");
    expect(html).toContain("The Codex program closed the connection before it replied. No other AI was asked.");
    expect(html).toContain("Technical details");
    expect(html).toContain("unexpected argument &#x27;--stdio&#x27; found");
  });

  it("renders the real reason on screen, not behind the toggle", () => {
    const html = renderToStaticMarkup(createElement(BackendMessageDetails, { message: REAL, context: { action: "get an answer" } }));
    const [shown] = html.split("backend-message-technical");
    expect(shown).toContain("The &#x27;example-new-model&#x27; model requires a newer version of Codex.");
    expect(shown).toContain("No other AI was asked.");
  });

  it("still finds the Rust wording it reads", () => {
    const source = readFileSync(new URL(`../../../../${CODEX_RS}`, import.meta.url), "utf8");
    expect(source).toContain("format!(\"Codex couldn't answer: {reason}{stop} {NO_OTHER_AI}\")");
    expect(source).toContain("const NO_OTHER_AI: &str = \"No other AI was asked.\";");
    expect(source).toContain("const TECHNICAL_DETAILS: &str = \"\\nTechnical details: \";");
    expect(source).toContain(REAL);
  });
});
