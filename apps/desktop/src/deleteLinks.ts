// Review & clean › Delete: the links and cloud-synced entries that stay, and the
// files that stay because a link points to them. Only the Delete dialog uses these, so they load with it and
// stay out of the main bundle.

import { keptCountPhrase } from "./reviewDeleteFlow";
import type { DeleteCheck, DeleteHeldLink, DeleteLinkHold, ReviewDeleteStayingLink } from "./types";

type StayingKind = ReviewDeleteStayingLink["kind"];

function files(count: number) {
  return `${count.toLocaleString()} file${count === 1 ? "" : "s"}`;
}

/**
 * "12 links stay where they are. Code Hangar never follows or deletes a link.
 * 30 files stay because a link points to them." Null when nothing stays for a
 * link or cloud service. Counts come from the check's kept groups (every entry
 * counted) when present, otherwise from the listed paths. The dialog lists
 * every one by path below it.
 */
export function stayingLinksLine(
  check: Pick<DeleteCheck, "stayingLinks" | "stayingLinksTotal"> & { kept?: DeleteCheck["kept"] }
): string | null {
  const listed = check.stayingLinks ?? [];
  const total = check.stayingLinksTotal ?? listed.length;
  if (total === 0) return null;
  const groups = check.kept && check.kept.length > 0 ? check.kept : null;
  const count = (kind: StayingKind) =>
    groups
      ? groups.filter((group) => group.reason === kind).reduce((sum, group) => sum + group.count, 0)
      : listed.filter((link) => link.kind === kind).length;
  if (!groups && listed.length < total) {
    const where = total === 1 ? "stays where it is" : "stay where they are";
    return `${total.toLocaleString()} links, synced items and files a link points to ${where}. Code Hangar never follows or deletes a link, or a file in this list that a link points to.`;
  }
  const unread = count("unreadLink");
  const links = count("link") + unread;
  const cloud = count("cloudOnly");
  const inside = count("insideLink");
  const targets = count("linkTarget");
  const beside = count("besideUnreadLink");
  const parts = [
    links > 0 ? keptCountPhrase("link", links) : null,
    cloud > 0 ? `${cloud.toLocaleString()} file${cloud === 1 ? "" : "s"} synced by a cloud service` : null,
    inside > 0 ? keptCountPhrase("insideLink", inside) : null
  ].filter((part): part is string => part !== null);
  const sentences: string[] = [];
  if (parts.length > 0) {
    const where = links + cloud + inside === 1 ? "stays where it is" : "stay where they are";
    sentences.push(`${parts.join(", ")} ${where}.`);
    if (links > 0) sentences.push("Code Hangar never follows or deletes a link.");
  }
  if (targets > 0) {
    sentences.push(targets === 1 ? "1 file stays because a link points to it." : `${files(targets)} stay because a link points to them.`);
  }
  if (unread > 0) {
    const where = unread === 1 ? "1 link points" : `${unread.toLocaleString()} links point`;
    // It could point anywhere in the list, so nothing else in it is deleted.
    const rest = beside > 0 ? `the other ${files(beside)} in this list ${beside === 1 ? "stays" : "stay"} too` : "nothing else in this list is deleted";
    sentences.push(`Code Hangar couldn't read where ${where}, so ${rest}.`);
  }
  return sentences.join(" ");
}

/**
 * Where one link that keeps the whole list points, in plain words:
 * "points to this folder" or "points to D:\app, which holds this folder".
 */
export function heldLinkWhere(link: DeleteHeldLink): string {
  if (link.levelsAbove <= 0) return "points to this folder itself";
  return `points to ${link.target}, which holds this folder`;
}

/**
 * Why every file stays when a link points back to the folder being cleaned or to a folder that
 * holds it. Plain words for both editions: what a link is, where it points, and why nothing is
 * deleted. Null when no such link keeps the list, or when the hold was passed.
 */
export function linkHoldExplanation(hold: DeleteLinkHold | null | undefined): { title: string; body: string } | null {
  if (!hold || hold.passed || hold.linksTotal === 0) return null;
  const count = hold.linksTotal;
  const toItself = hold.links.every((link) => link.levelsAbove <= 0);
  const where = toItself ? "back to this folder" : "to a folder that holds this one";
  const title = count === 1
    ? `Nothing here will be deleted: a link points ${where}.`
    : `Nothing here will be deleted: ${count.toLocaleString()} links point back to this folder or a folder that holds it.`;
  const body = [
    "A link (a junction or symbolic link) shows a folder's files in a second place.",
    "Deleting the files here would also empty what the link shows.",
    "Code Hangar never follows or deletes a link, so it keeps every file in this list."
  ].join(" ");
  return { title, body };
}

/** The line shown once a check passed the link hold. One link or several, said correctly. */
export function linkHoldPassedLine(links: number): string {
  if (links === 1) {
    return "The link stays where it is and isn't followed. What it points to outside this list isn't touched. Every other file in this list can be deleted.";
  }
  return "The links stay where they are and aren't followed. What they point to outside this list isn't touched. Every other file in this list can be deleted.";
}

/** How many staying entries the check counted but didn't list by path. */
export function stayingLinksNotListed(check: Pick<DeleteCheck, "stayingLinks" | "stayingLinksTotal">): number {
  const listed = check.stayingLinks?.length ?? 0;
  return Math.max(0, (check.stayingLinksTotal ?? listed) - listed);
}
