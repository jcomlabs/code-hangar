// What the start-up screen says while Code Hangar's list opens. The first start
// after an update can take about a minute (the list is updated once), and a bar
// that stops moving with "Opening your project list…" under it looks stuck. After
// a short wait the generic messages give way to one that says why. A specific
// message from the backend (waiting for another Code Hangar, shrinking the data
// file) is always shown as it is.

export const STARTUP_LONG_WAIT_MS = 10_000;

export const STARTUP_LONG_WAIT_DETAIL =
  "This is taking longer than usual. The first start after an update can take about a minute while Code Hangar updates your project list. It happens once.";

const GENERIC_STARTUP_MESSAGES = new Set([
  "",
  "Opening your project list…",
  "Finishing a bounded project-list update…"
]);

export function startupWaitDetail(message: string | null | undefined, elapsedMs: number): string {
  const text = message ?? "";
  if (elapsedMs >= STARTUP_LONG_WAIT_MS && GENERIC_STARTUP_MESSAGES.has(text.trim())) {
    return STARTUP_LONG_WAIT_DETAIL;
  }
  return text;
}
