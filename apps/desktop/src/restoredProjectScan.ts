/**
 * After Recovery restores a project to its original folder, Code Hangar puts
 * that project back on the list (hangar-api restore_catalog). Without a scan it
 * then sits at "Not scanned yet" until the person presses Re-scan, so the
 * restore starts the same scan that adding a folder starts. Scanning only
 * reads files.
 */

import { presentBackendError } from "./backendMessage";

export type RestoredProjectScan = "started" | "alreadyScanning" | { failed: string };

export interface RestoredProjectScanDeps {
  /** True while a scan already covers this project folder. */
  isScanning: (rootId: number) => boolean;
  /** Starts one scan job for these project folders (api.scanStart, then its status). */
  startScan: (rootIds: number[]) => Promise<void>;
}

/**
 * Starts the normal scan for project folders a restore put back on the list,
 * skipping any a scan already covers. Never throws: a scan that can't start is
 * reported, and the restore itself stays done.
 */
export async function scanRestoredProjects(rootIds: Iterable<number>, deps: RestoredProjectScanDeps): Promise<RestoredProjectScan> {
  const unique = Array.from(new Set(rootIds));
  const toScan = unique.filter((rootId) => !deps.isScanning(rootId));
  if (toScan.length === 0) return "alreadyScanning";
  try {
    await deps.startScan(toScan);
    return "started";
  } catch (error) {
    return { failed: presentBackendError(error).reason };
  }
}

/** One sentence for the restore message: what happens to the re-added project now. */
export function restoredProjectScanNote(scan: RestoredProjectScan, count = 1): string {
  const one = count === 1;
  if (scan === "started") return `Code Hangar is scanning ${one ? "it" : "them"} now. Scanning only reads your files.`;
  if (scan === "alreadyScanning") return `${one ? "It's" : "They're"} already being scanned.`;
  return `Couldn't start ${one ? "its" : "their"} scan yet: ${scan.failed}. Use Re-scan on the project.`;
}
