import { useCallback, useEffect, useRef, type KeyboardEvent } from "react";

/**
 * Keyboard focus for inline confirmations: a Delete… button that swaps itself
 * for a small "are you sure?" block in place.
 *
 * - Opening: the block's first safe control takes focus through `autoFocus`.
 *   That is a delete-acknowledgement checkbox whose only effect is enabling the
 *   final button, otherwise Cancel / Keep it. Never the destructive button, and
 *   never an option or consent checkbox.
 * - Cancel, Keep it or Escape: focus goes back to the button that opened it.
 * - Done (deleted, discarded, approved): that button or row is often gone, so
 *   focus goes to the next row's trigger, then the previous row's, then the
 *   fallbacks the caller names (a result message, a text box, a heading).
 * - Only focus that was lost moves. A select the person changed keeps focus.
 *
 * This generalises the KeptNotesCard and UnlinkedPreviousVersions logic, which
 * stay as they are (their code is pinned by a11y-layout-guards.test.tsx).
 */

export type InlineConfirmClose = "cancelled" | "done";

type Focusable = { isConnected: boolean; disabled?: boolean; focus(): void };

/** Pure: where focus goes when an inline confirmation closes. */
export function inlineConfirmFocusTarget<T extends Focusable>(
  how: InlineConfirmClose,
  trigger: T | null | undefined,
  fallbacks: ReadonlyArray<T | null | undefined>
): T | null {
  if (how === "cancelled" && trigger && trigger.isConnected && !trigger.disabled) return trigger;
  for (const candidate of fallbacks) {
    if (candidate && candidate.isConnected && !candidate.disabled) return candidate;
  }
  return null;
}

/**
 * Pure: whether a change of the open key closes a confirmation in a way that
 * should move focus, and how it closed.
 * - Anything still open (including a switch from A to B): no move.
 * - Nothing was open: no move.
 * - Focus is still somewhere real (a select the person changed): no move.
 */
export function inlineConfirmTransition(
  lastOpenKey: string | null,
  openKey: string | null,
  cancelledKey: string | null,
  focusLost: boolean
): { how: InlineConfirmClose } | null {
  if (openKey !== null) return null;
  if (lastOpenKey === null) return null;
  if (!focusLost) return null;
  return { how: cancelledKey === lastOpenKey ? "cancelled" : "done" };
}

/**
 * Pure: the rows to try after `key` is removed from `order`: the next one, then
 * the previous one. Computed before the removal, because afterwards `key` is
 * no longer in the list.
 */
export function inlineConfirmNeighbours<K>(order: ReadonlyArray<K>, key: K): K[] {
  const index = order.indexOf(key);
  if (index < 0) return [];
  const neighbours: K[] = [];
  if (index + 1 < order.length) neighbours.push(order[index + 1]);
  if (index > 0) neighbours.push(order[index - 1]);
  return neighbours;
}

function focusIsLost(): boolean {
  if (typeof document === "undefined") return false;
  const active = document.activeElement;
  return active === null || active === document.body;
}

/**
 * Callback ref for a result message that replaces a whole card (the last item
 * deleted): it takes focus only when focus fell to the page.
 */
export function focusIfFocusLost(node: HTMLElement | null): void {
  if (node && focusIsLost()) node.focus();
}

type TriggerLookup = (key: string) => HTMLElement | undefined;

/**
 * `fallbacks` is read when a confirmation closes, with a lookup for any
 * registered trigger and the key that just closed (the open key is null by then).
 */
export function useInlineConfirmFocus(
  openKey: string | null,
  fallbacks: (triggerFor: TriggerLookup, closedKey: string) => ReadonlyArray<HTMLElement | null | undefined> = () => []
) {
  const triggers = useRef(new Map<string, HTMLElement>());
  const lastOpenKey = useRef<string | null>(null);
  const cancelledKey = useRef<string | null>(null);
  const neighbourKeys = useRef<string[]>([]);
  const fallbacksRef = useRef(fallbacks);
  fallbacksRef.current = fallbacks;

  useEffect(() => {
    const closed = lastOpenKey.current;
    if (openKey !== null) {
      if (openKey !== closed) cancelledKey.current = null;
      lastOpenKey.current = openKey;
      return;
    }
    const cancelled = cancelledKey.current;
    const neighbours = neighbourKeys.current;
    lastOpenKey.current = null;
    cancelledKey.current = null;
    neighbourKeys.current = [];
    const transition = inlineConfirmTransition(closed, openKey, cancelled, focusIsLost());
    if (!transition || closed === null) return;
    const lookup: TriggerLookup = (key) => triggers.current.get(key);
    const candidates = [...neighbours.map(lookup), ...fallbacksRef.current(lookup, closed)];
    inlineConfirmFocusTarget(transition.how, lookup(closed), candidates)?.focus();
  }, [openKey]);

  /** Ref for the button that opens the confirmation for `key`. */
  const triggerRef = useCallback((key: string) => (node: HTMLElement | null) => {
    if (node) triggers.current.set(key, node);
    else triggers.current.delete(key);
  }, []);

  /** The registered trigger for `key`, for another confirmation's fallbacks. */
  const triggerFor = useCallback((key: string) => triggers.current.get(key), []);

  /** Call from Cancel / Keep it / Escape, before clearing the open key. */
  const markCancelled = useCallback(() => {
    cancelledKey.current = lastOpenKey.current;
  }, []);

  /** Call when the final button is pressed, before the row is removed. */
  const rememberNeighbours = useCallback((order: ReadonlyArray<string>, key: string) => {
    neighbourKeys.current = inlineConfirmNeighbours(order, key);
  }, []);

  /** onKeyDown for the confirmation block: Escape cancels unless busy. */
  const onConfirmKeyDown = useCallback(
    (cancel: () => void, busy: boolean) => (event: KeyboardEvent) => {
      if (event.key !== "Escape" || busy) return;
      event.stopPropagation();
      event.preventDefault();
      markCancelled();
      cancel();
    },
    [markCancelled]
  );

  return { triggerRef, triggerFor, markCancelled, rememberNeighbours, onConfirmKeyDown };
}
