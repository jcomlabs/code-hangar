import { useLayoutEffect, type RefObject } from "react";
import type { FilePreview, PreviewMode } from "../../types";

export interface ReaderPosition { top: number; left: number }
export const READER_POSITION_LIMIT = 200;

/** Numeric offsets only: never file bodies, paths, persistent storage or reads. */
export function createReaderPositionStore(limit = READER_POSITION_LIMIT) {
  const positions = new Map<string, ReaderPosition>();
  return {
    get(key: string): ReaderPosition | undefined {
      const position = positions.get(key);
      if (!position) return undefined;
      positions.delete(key);
      positions.set(key, position);
      return { ...position };
    },
    set(key: string, position: ReaderPosition) {
      if (limit < 1 || !Number.isFinite(position.top) || !Number.isFinite(position.left)) return;
      positions.delete(key);
      positions.set(key, { top: Math.max(0, position.top), left: Math.max(0, position.left) });
      while (positions.size > limit) positions.delete(positions.keys().next().value!);
    },
    clear() { positions.clear(); }
  };
}

const readerPositions = createReaderPositionStore();

export function readerPositionKey(preview: Pick<FilePreview, "nodeId" | "projectId" | "mode" | "state"> | null, mode: PreviewMode, reading: boolean): string | null {
  // The requested mode can change before its authorized preview arrives.
  if (!reading || !preview || preview.state !== "ready" || preview.mode !== mode || (mode !== "rendered" && mode !== "source")) return null;
  return `${preview.projectId}:${preview.nodeId}:${mode}`;
}

export function clampReaderPosition(position: ReaderPosition, surface: Pick<HTMLElement, "scrollHeight" | "scrollWidth" | "clientHeight" | "clientWidth">): ReaderPosition {
  return {
    top: Math.max(0, Math.min(position.top, surface.scrollHeight - surface.clientHeight)),
    left: Math.max(0, Math.min(position.left, surface.scrollWidth - surface.clientWidth))
  };
}

/** Listen before navigation, not during cleanup after a shorter document has
 * already clamped scrollTop. The DOM marker rejects queued old-document events.
 * The one-frame restore follows outline layout, never changes keyboard focus,
 * and yields to user input or a pending explicit fragment destination. */
export function attachReaderPosition(
  surface: HTMLElement,
  key: string,
  skipRestore: () => boolean,
  store = readerPositions,
  frames = {
    request: (callback: FrameRequestCallback) => window.requestAnimationFrame(callback),
    cancel: (id: number) => window.cancelAnimationFrame(id)
  }
): () => void {
  const saved = store.get(key) ?? { top: 0, left: 0 };
  let active = true;
  let ready = false;
  const sameDocument = () => active && surface.dataset.readerPositionKey === key;
  const remember = () => {
    if (ready && sameDocument()) store.set(key, { top: surface.scrollTop, left: surface.scrollLeft });
  };
  const interrupt = () => { if (sameDocument()) ready = true; };
  surface.addEventListener("scroll", remember, { passive: true });
  for (const event of ["wheel", "pointerdown", "touchstart", "keydown"]) surface.addEventListener(event, interrupt, { passive: true });
  const frame = frames.request(() => {
    if (!sameDocument()) return;
    if (!ready && !skipRestore()) {
      const restored = clampReaderPosition(saved, surface);
      surface.scrollTop = restored.top;
      surface.scrollLeft = restored.left;
    }
    ready = true;
    remember();
  });
  return () => {
    active = false;
    frames.cancel(frame);
    surface.removeEventListener("scroll", remember);
    for (const event of ["wheel", "pointerdown", "touchstart", "keydown"]) surface.removeEventListener(event, interrupt);
  };
}

export function useReaderPosition(surfaceRef: RefObject<HTMLElement | null>, key: string | null, revision: unknown, skipRestore: () => boolean) {
  useLayoutEffect(() => {
    const surface = surfaceRef.current;
    if (!surface || !key) return;
    return attachReaderPosition(surface, key, skipRestore);
  }, [surfaceRef, key, revision, skipRestore]);
}
