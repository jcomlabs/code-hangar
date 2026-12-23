import { ChevronDown, ChevronUp, Search, X } from "lucide-react";
import { forwardRef, useCallback, useEffect, useImperativeHandle, useRef, useState, type RefObject } from "react";

import { findReaderMatches, paintReaderHighlights, readerFindShortcut, readerMatchIndex, readerMatchRanges, readerTextSnapshot, revealReaderMatch, READER_FIND_QUERY_LIMIT } from "./readerFindModel";

export interface ReaderFindHandle { open: () => void }

export const ReaderFind = forwardRef<ReaderFindHandle, {
  surfaceRef: RefObject<HTMLElement | null>;
  enabled: boolean;
  contentRevision: unknown;
}>(function ReaderFind({ surfaceRef, enabled, contentRevision }, ref) {
  const [isOpen, setIsOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [result, setResult] = useState<{ ranges: Range[]; limited: boolean; textLimited: boolean }>({ ranges: [], limited: false, textLimited: false });
  const [active, setActive] = useState(0);
  const [searching, setSearching] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const returnFocusRef = useRef<HTMLElement | null>(null);

  const open = useCallback(() => {
    if (!enabled) return;
    if (!isOpen) returnFocusRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setIsOpen(true);
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [enabled, isOpen]);

  const close = useCallback(() => {
    setIsOpen(false);
    const previous = returnFocusRef.current;
    if (previous?.isConnected && previous !== document.body) previous.focus({ preventScroll: true });
    else if (surfaceRef.current) {
      // The reading region is a normal Tab stop. Only make older/unmarked
      // surfaces programmatically focusable; never remove an existing tabIndex.
      if (!surfaceRef.current.hasAttribute("tabindex")) surfaceRef.current.tabIndex = -1;
      surfaceRef.current.focus({ preventScroll: true });
    }
  }, [surfaceRef]);

  useImperativeHandle(ref, () => ({ open }), [open]);

  useEffect(() => {
    if (isOpen && enabled) {
      inputRef.current?.focus();
      inputRef.current?.select();
    }
  }, [enabled, isOpen]);

  useEffect(() => {
    if (!enabled) setIsOpen(false);
  }, [enabled]);

  useEffect(() => {
    if (!enabled) return;
    const onKeyDown = (event: KeyboardEvent) => {
      const action = readerFindShortcut(event, enabled, isOpen, Boolean(document.querySelector('[role="dialog"][aria-modal="true"]')));
      if (!action) return;
      event.preventDefault();
      if (action === "open") open();
      else if (action === "close") close();
      else if (!searching && result.ranges.length > 0) setActive((current) => readerMatchIndex(current, result.ranges.length, action === "previous" ? -1 : 1));
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [enabled, isOpen, open, close, result.ranges.length, searching]);

  useEffect(() => {
    setResult({ ranges: [], limited: false, textLimited: false });
    setActive(0);
    if (!isOpen || !enabled || !query.trim()) { setSearching(false); return; }
    setSearching(true);
    const timeout = window.setTimeout(() => {
      const content = surfaceRef.current?.querySelector<HTMLElement>(".markdown-preview, .source-preview");
      if (content) {
        const snapshot = readerTextSnapshot(content);
        const found = findReaderMatches(snapshot.text, query, caseSensitive);
        setResult({ ranges: readerMatchRanges(snapshot, found.matches), limited: found.limited, textLimited: snapshot.limited });
        setActive(0);
      }
      setSearching(false);
    }, 100);
    return () => window.clearTimeout(timeout);
  }, [isOpen, enabled, contentRevision, query, caseSensitive, surfaceRef]);

  useEffect(() => {
    if (!isOpen || !enabled) return;
    const cleanup = paintReaderHighlights(result.ranges, active);
    const content = surfaceRef.current?.querySelector<HTMLElement>(".markdown-preview, .source-preview");
    if (result.ranges[active] && surfaceRef.current && content) revealReaderMatch(result.ranges[active], surfaceRef.current, content);
    return cleanup;
  }, [active, enabled, isOpen, result, surfaceRef]);

  if (!enabled || !isOpen) return null;
  const count = result.ranges.length;
  const status = !query.trim() ? "Type to find" : searching ? "Finding…" : count === 0 ? "No matches" : `${active + 1} of ${count}${result.limited ? "+" : ""}`;
  return (
    <div className="reader-find" role="search" aria-label="Find in this file">
      <Search size={15} aria-hidden="true" />
      <input ref={inputRef} type="search" value={query} maxLength={READER_FIND_QUERY_LIMIT} aria-label="Find in this file" placeholder="Find in this file…" spellCheck={false} onChange={(event) => setQuery(event.target.value)} onKeyDown={(event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          if (!searching && count > 0) setActive((current) => readerMatchIndex(current, count, event.shiftKey ? -1 : 1));
        }
      }} />
      <button type="button" aria-label="Match case" aria-pressed={caseSensitive} data-help="Match upper- and lower-case letters exactly." onClick={() => setCaseSensitive((value) => !value)}>Aa</button>
      <span className="reader-find-status" role="status" aria-live="polite">{status}</span>
      <button type="button" aria-label="Previous match" data-help="Go to the previous match. Shift+Enter or Shift+F3." disabled={count === 0 || searching} onClick={() => setActive((current) => readerMatchIndex(current, count, -1))}><ChevronUp size={16} /></button>
      <button type="button" aria-label="Next match" data-help="Go to the next match. Enter or F3." disabled={count === 0 || searching} onClick={() => setActive((current) => readerMatchIndex(current, count, 1))}><ChevronDown size={16} /></button>
      <button type="button" aria-label="Close Find" data-help="Close Find and go back to reading (Esc)." onClick={close}><X size={16} /></button>
      {result.textLimited || result.limited ? <small className="reader-find-limit">{result.textLimited ? "Find looks only at the first 2 million characters shown. " : ""}{result.limited ? "Showing the first 1,000 matches. Type more to narrow it down." : ""}</small> : null}
    </div>
  );
});
