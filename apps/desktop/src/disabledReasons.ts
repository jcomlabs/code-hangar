// Why a right-click menu item is off, in one short sentence (first-use review,
// 27 Nov 2026: greyed-out items described what they do, never why they were off).

import type { CapabilityCheckState } from "./capabilityPresentation";

/**
 * A tree row with no entry of its own in Code Hangar's list (no node id) can't be
 * opened, shown in File Explorer or checked. The example projects' folders in the
 * browser preview are like this.
 */
export function notInListReason(name: string): string {
  return `Off for ${name}: Code Hangar's list has no entry of its own for it.`;
}

/** The Details panel's file checks need an open file. */
export const INSPECTOR_NO_FILE_REASON = "Off until a file is open here.";

/** Check if in use belongs to the file actions, which some versions leave out. */
export const CHECK_IN_USE_OFF_REASON = "Off in this version: it can't back up or move files, so it doesn't check which programs have them open.";

/** The first moments after start, before Code Hangar knows whether this version has file actions. */
export const CHECK_IN_USE_CHECKING_REASON = "Off while Code Hangar checks what this version can do.";

/** The check for file actions failed, so nothing is known about the edition. */
export const CHECK_IN_USE_CHECK_FAILED_REASON = "Off: Code Hangar couldn't check whether this version can back up or move files. Close and reopen Code Hangar to check again.";

/**
 * Why Check if in use is off because of the file-actions check, or null when that
 * check allows it. Each state has its own reason: still checking, couldn't check,
 * or this version has no file actions.
 */
export function checkInUseOffReason(available: boolean, check: CapabilityCheckState): string | null {
  if (check === "checking") return CHECK_IN_USE_CHECKING_REASON;
  if (check === "unavailable") return CHECK_IN_USE_CHECK_FAILED_REASON;
  return available ? null : CHECK_IN_USE_OFF_REASON;
}

/** A Details panel button's help: why it is off while disabled, otherwise what it does. */
export function inspectorActionHelp(help: string, disabledReason: string | null): string {
  return disabledReason ?? help;
}
