// Refresh: where each project's folder is now (owner decisions, 20 Nov 2026).
// A project moved on the same drive is followed; one that can't be found stays in
// the list, marked, with Remove / Check again / Locate… offered. Nothing is removed
// on its own.
import type { ProjectLocation } from "./types";

export type MarkedLocationStatus = "missing" | "driveOff";

export function isMarkedLocation(location: ProjectLocation | null | undefined): location is ProjectLocation & { status: MarkedLocationStatus } {
  return location?.status === "missing" || location?.status === "driveOff";
}

export function markedOrNull(location: ProjectLocation | null | undefined): (ProjectLocation & { status: MarkedLocationStatus }) | null {
  return isMarkedLocation(location) ? location : null;
}

export function locationPillLabel(status: MarkedLocationStatus): string {
  return status === "driveOff" ? "Drive not connected" : "Not found";
}

export function locationHelp(location: ProjectLocation & { status: MarkedLocationStatus }): string {
  const drive = location.path.slice(0, 2);
  return location.status === "driveOff"
    ? `${drive} isn't connected, so Code Hangar can't see this project. Connect it and choose Check again. Nothing was removed.`
    : `This project's folder isn't at ${location.path} any more and Windows couldn't follow it. Right-click: Locate… to find it, Check again, or Remove. Nothing was removed.`;
}

/** The one status line a Refresh ends with. */
export function refreshSummary(followed: ProjectLocation[], marked: ProjectLocation[], failedToFollow: number): string {
  const parts: string[] = [];
  if (followed.length > 0) {
    parts.push(followed.length === 1
      ? `Followed 1 moved project to ${followed[0].newPath ?? "its new folder"}`
      : `Followed ${followed.length} moved projects to their new folders`);
  }
  const missing = marked.filter((location) => location.status === "missing").length;
  const driveOff = marked.filter((location) => location.status === "driveOff").length;
  if (missing > 0) parts.push(`${missing} project${missing === 1 ? "" : "s"} not found`);
  if (driveOff > 0) parts.push(`${driveOff} on a drive that isn't connected`);
  if (failedToFollow > 0) parts.push(`${failedToFollow} moved project${failedToFollow === 1 ? "" : "s"} couldn't be followed`);
  if (parts.length === 0) return "Every project is where Code Hangar expects it. Now looking for new projects…";
  return `${parts.join("; ")}. Nothing was removed. Now looking for new projects…`;
}
