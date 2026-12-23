// The Viewer editor's hold: while a close, a put back or an undo of a file
// settles, its editor is read-only, so nothing typed meanwhile can be dropped
// by it. Pure and injectable, so the hold is tested by behaviour rather than
// by reading the view's source.
import type { ViewerDraft } from "./standaloneSession";
import { viewerPutBackKeepsTyping } from "./viewerDocumentRules";

/** Holds per file key: how many flows hold its editor now. */
export type ViewerHolds = Readonly<Record<string, number>>;

export function viewerHoldTaken(holds: ViewerHolds, key: string): ViewerHolds {
  return { ...holds, [key]: (holds[key] ?? 0) + 1 };
}

export function viewerHoldReleased(holds: ViewerHolds, key: string): ViewerHolds {
  const left = (holds[key] ?? 1) - 1;
  const next = { ...holds };
  if (left > 0) next[key] = left;
  else delete next[key];
  return next;
}

export function viewerEditorHeld(holds: ViewerHolds, key: string): boolean {
  return (holds[key] ?? 0) > 0;
}

/**
 * Take a hold on `key`'s editor now (synchronously, through `update`, e.g. a
 * React state setter) and return its release. Releasing twice releases once,
 * so another flow's hold on the same file is never let go by mistake.
 */
export function takeViewerHold(update: (change: (holds: ViewerHolds) => ViewerHolds) => void, key: string): () => void {
  update((holds) => viewerHoldTaken(holds, key));
  let released = false;
  return () => {
    if (released) return;
    released = true;
    update((holds) => viewerHoldReleased(holds, key));
  };
}

/**
 * Run `work` with the editor held: the hold is taken before `work` starts (so
 * before its first await) and released however it ends (done, cancelled,
 * thrown).
 */
export async function withViewerEditorHold<T>(hold: () => () => void, work: () => Promise<T>): Promise<T> {
  const release = hold();
  try {
    return await work();
  } finally {
    release();
  }
}

export type ViewerPutBackOutcome<R> =
  | { status: "cancelled" }
  | { status: "failed"; error: unknown }
  /** `keptTyping`: text was typed while it ran; it stays (viewerPutBackKeepsTyping). */
  | { status: "restored"; result: R; keptTyping: boolean };

/**
 * A put back (Undo last change, an unfinished save's text from before, a
 * previous version): hold the editor, remember what it held, ask, put back,
 * then say whether text was typed meanwhile. `settle` runs while the editor
 * is still held, so the text it decides about can't change under it. The hold
 * is released on every path, a throw from `confirm` or `settle` included.
 */
export async function runViewerPutBackFlow<R>(input: {
  hold: () => () => void;
  /** The file's draft as it is now (the live state, not a render's copy). */
  currentDraft: () => ViewerDraft | undefined;
  confirm: () => Promise<boolean>;
  putBack: () => Promise<R>;
  settle?: (outcome: ViewerPutBackOutcome<R>) => void;
}): Promise<ViewerPutBackOutcome<R>> {
  return withViewerEditorHold(input.hold, async () => {
    const startText = input.currentDraft()?.text;
    let outcome: ViewerPutBackOutcome<R>;
    if (!await input.confirm()) {
      outcome = { status: "cancelled" };
    } else {
      try {
        const result = await input.putBack();
        outcome = { status: "restored", result, keptTyping: viewerPutBackKeepsTyping(startText, input.currentDraft()) };
      } catch (error) {
        outcome = { status: "failed", error };
      }
    }
    input.settle?.(outcome);
    return outcome;
  });
}
