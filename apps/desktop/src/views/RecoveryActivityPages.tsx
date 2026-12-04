import { useEffect, useRef, useState } from "react";
import { ChevronDown, ChevronUp } from "lucide-react";
import { api } from "../api";
import { backendErrorLine } from "../backendMessage";
import type { MutationActivityLog } from "../types";

type Section = "backups" | "operations";
type Request = { cursors: number[]; recent: MutationActivityLog };

/**
 * What one Recovery list shows, from the pages asked for and the answers received. Pure, so
 * it is tested without a window. The displayed page stays while another loads or fails; an
 * answer or failure counts only for the exact request (cursors and Recovery snapshot) that
 * asked for it, so a late one never replaces a newer page.
 */
export function recoveryPageView({ section, recent, enabled, expanded, cursors, loaded, failure }: {
  section: Section;
  recent: MutationActivityLog | null;
  enabled: boolean;
  expanded: boolean;
  cursors: number[];
  loaded: (Request & { log: MutationActivityLog }) | null;
  failure: (Request & { cause: unknown }) | null;
}) {
  const onOlderPage = enabled && expanded && cursors.at(-1) != null;
  const displayed = onOlderPage ? loaded : null;
  const log = displayed?.log ?? recent;
  const displayedCursors = displayed?.cursors ?? [];
  const next = section === "backups" ? log?.backupsNextBeforeId : log?.operationsNextBeforeId;
  const error = onOlderPage && failure?.cursors === cursors && failure.recent === recent ? failure : null;
  const loading = onOlderPage && !error && !(loaded?.cursors === cursors && loaded.recent === recent);
  return { log, displayedCursors, next, error, loading, page: displayedCursors.length + 1 };
}

export function useRecoveryActivityPages(section: Section, recent: MutationActivityLog | null, enabled: boolean) {
  const [expanded, setExpanded] = useState(false);
  const [cursors, setCursors] = useState<number[]>([]);
  const [loaded, setLoaded] = useState<(Request & { log: MutationActivityLog }) | null>(null);
  const [failure, setFailure] = useState<(Request & { cause: unknown }) | null>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const navRef = useRef<HTMLElement>(null);
  const beforeId = cursors.at(-1);

  useEffect(() => {
    if (!expanded || !enabled || !recent || beforeId == null) return;
    let current = true;
    const onFailure = (cause: unknown) => {
      if (current) setFailure({ cursors, recent, cause });
    };
    void api.mutationActivityLog(80, null, section === "backups" ? beforeId : null, section === "operations" ? beforeId : null)
      .then((log) => {
        if (!log.enabled) {
          onFailure(log.message);
        } else if (current) {
          setFailure(null);
          setLoaded({ cursors, recent, log });
        }
      }, onFailure);
    return () => { current = false; };
  }, [section, recent, expanded, enabled, beforeId, cursors]);

  const { log, displayedCursors, next, error, loading, page } = recoveryPageView({ section, recent, enabled, expanded, cursors, loaded, failure });
  const previousPage = useRef(page);
  useEffect(() => {
    if (previousPage.current === page) return;
    previousPage.current = page;
    if (expanded && (document.activeElement === document.body || navRef.current?.contains(document.activeElement))) {
      headingRef.current?.focus();
    }
  }, [page, expanded]);

  function toggle() {
    setExpanded(!expanded);
    setCursors([]);
    setLoaded(null);
    setFailure(null);
  }
  return {
    expanded, toggle, log, headingRef, navRef, page, next, loading, error,
    older: () => { if (next != null) setCursors([...displayedCursors, next]); },
    newer: () => {
      if (displayedCursors.length === 1) setLoaded(null);
      setCursors(displayedCursors.slice(0, -1));
    },
    retry: () => { setCursors([...cursors]); }
  };
}

export function RecoveryActivityControls({ pages, label, total, count, previewLimit, busy, enabled }: {
  pages: ReturnType<typeof useRecoveryActivityPages>;
  label: "backups" | "actions";
  total: number;
  count: number;
  previewLimit: number;
  busy: boolean;
  enabled: boolean;
}) {
  const availableCount = enabled ? total : count;
  if (availableCount <= previewLimit && !pages.expanded && (!enabled || pages.next == null)) return null;
  const multiplePages = enabled && (pages.page > 1 || pages.next != null || pages.error != null);
  const browse = multiplePages ? "Browse" : "Show all";
  return (
    <>
      <button type="button" className="secondary-button recovery-disclosure-button" aria-expanded={pages.expanded}
        onClick={pages.toggle} data-help={`Show or hide the full list of ${label}. Nothing changes.`}>
        {pages.expanded ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
        <span>{pages.expanded ? `Show fewer ${label}` : `${browse} ${availableCount} ${label}`}</span>
      </button>
      {pages.expanded && multiplePages ? (
        <>
          <nav className="recovery-history-pagination" aria-label={`Pages of ${label}`} aria-busy={pages.loading} ref={pages.navRef}>
            <button type="button" className="secondary-button" disabled={pages.page === 1 || pages.loading || busy} onClick={pages.newer}
              data-help={`Show the previous page of ${label}. Nothing changes.`}>
              Newer {label}
            </button>
            <span role="status">{pages.loading ? `Loading ${label}…` : `Page ${pages.page} · ${count} ${count === 1 ? label.slice(0, -1) : label}`}</span>
            <button type="button" className="secondary-button" disabled={pages.next == null || pages.loading || busy} onClick={pages.older}
              data-help={`Show the next page of ${label}. Each page lists up to 80.`}>
              Older {label}
            </button>
            {pages.error && <button type="button" className="secondary-button" disabled={busy} onClick={pages.retry}>Retry loading {label}</button>}
          </nav>
          {pages.error && <p role="alert" className="scan-error">{backendErrorLine(pages.error.cause, `load this page of ${label}`)}</p>}
        </>
      ) : null}
    </>
  );
}
