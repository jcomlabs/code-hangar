// Several screens re-read the whole project list: adding a project, the end of
// a scan, Re-scan, closing Viewer. The reads run side by side and can finish in
// any order. A read taken while a scan was still running ("Out of date", 0 project
// docs) must never replace one taken after the scan finished.
//
// Each read takes a ticket before it asks the backend. When it finishes it may
// replace the list only if no read that started later has already done so.
// Reads that finish in the order they started all apply, exactly as before.

export interface ProjectListOrder {
  /** Call just before asking the backend for the list. */
  issue(): number;
  /** Call when that read finished: true means this list may be shown. */
  accept(ticket: number): boolean;
}

export function createProjectListOrder(): ProjectListOrder {
  let issued = 0;
  let applied = 0;
  return {
    issue() {
      issued += 1;
      return issued;
    },
    accept(ticket) {
      if (ticket < applied) return false;
      applied = ticket;
      return true;
    }
  };
}
