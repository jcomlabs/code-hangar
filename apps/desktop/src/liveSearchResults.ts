import { api } from "./api";
import { backendErrorLine } from "./backendMessage";
import type { DeepSearchHit, DeepSearchStatus, DocumentHit } from "./types";

/** Docs, code, then live results share one list. A database may have several distinct matches. */
export function appendSearchHits(current: DocumentHit[], incoming: DocumentHit[], limit: number) {
  const fileKey = (hit: DocumentHit) => `${hit.projectId}:${hit.path.replaceAll("\\", "/")}`;
  const isFile = (hit: DocumentHit) => hit.kind !== "database" && hit.kind !== "conversation";
  const knownFiles = new Set(current.filter(isFile).map(fileKey));
  const hits = [...current];
  for (const hit of incoming) {
    if (isFile(hit)) {
      const key = fileKey(hit);
      if (knownFiles.has(key)) continue;
      knownFiles.add(key);
    }
    if (hits.length >= limit) return { hits, truncated: true };
    hits.push(hit);
  }
  return { hits, truncated: false };
}

/** A deep-search result as a row of Search inside files. A row with no place in Code
 *  Hangar's list gets a negative number so rows stay distinct; it opens in File Explorer. */
export function deepSearchHitToDocumentHit(hit: DeepSearchHit, jobId: string): DocumentHit {
  return {
    nodeId: hit.nodeId ?? -hit.id,
    projectId: hit.projectId ?? -1,
    title: hit.title,
    path: hit.path,
    snippet: hit.snippet,
    kind: hit.kind,
    sessionPath: hit.sessionPath,
    deepJobId: jobId,
    deepHitId: hit.id,
    matchBytes: hit.matchBytes ?? null
  };
}

/** The status-bar line when a deep search ends. It counts what the page lists
 * (docs already found aren't counted twice) and says "stopped" after a Stop. */
export function deepSearchEndLine(state: string, shown: number, truncated: boolean): string {
  const count = `${shown}${truncated ? "+" : ""} more result${shown === 1 && !truncated ? "" : "s"}`;
  if (state === "stopped") return `Search inside files stopped: ${count} found before you stopped it.`;
  if (state === "failed") return `Search inside files couldn't finish: ${count} found before it stopped.`;
  return `Search inside files finished: ${count}.`;
}

interface SearchListener {
  isCurrent(): boolean;
  onHits(hits: DocumentHit[]): void;
  onStatus(status: DeepSearchStatus): void;
  onNote(note: string): void;
  onMessage(message: string): void;
}

/** Follow just this search. A newer search owns the screen as soon as it starts. */
export async function followDeepSearch(
  jobId: string, initialHits: DocumentHit[], documentLimit: number, listener: SearchListener
) {
  let visibleHits = initialHits;
  let from = 0;
  // What the page lists: the docs already found aren't counted twice.
  let shown = 0;
  for (;;) {
    await new Promise((resolve) => window.setTimeout(resolve, 1000));
    if (!listener.isCurrent()) return;
    let status: DeepSearchStatus;
    try {
      status = await api.deepSearchStatus(jobId, from);
    } catch (error) {
      if (listener.isCurrent()) listener.onNote(backendErrorLine(error, "follow the search"));
      break;
    }
    if (!listener.isCurrent()) return;
    from = status.hitCount;
    const merged = appendSearchHits(visibleHits, status.hits.map((hit) => deepSearchHitToDocumentHit(hit, jobId)), documentLimit);
    const added = merged.hits.length - visibleHits.length;
    visibleHits = merged.hits;
    if (added > 0) listener.onHits(visibleHits);
    shown += added;
    if (merged.truncated && (status.state === "running" || status.state === "done")) {
      if (status.state === "running") void api.deepSearchCancel(jobId).catch(() => undefined);
      listener.onStatus({ ...status, state: "done", truncated: true });
      listener.onMessage(`Showing the first ${visibleHits.length} search results.`);
      break;
    }
    listener.onStatus(status);
    if (status.state !== "running") {
      if (status.message) listener.onNote(status.message);
      listener.onMessage(deepSearchEndLine(status.state, shown, status.truncated));
      break;
    }
  }
}
