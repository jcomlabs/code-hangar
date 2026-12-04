import { useCallback, useLayoutEffect, useRef, type KeyboardEvent } from "react";
import { dialogFocusableElements, focusDialogInitialControl, moveDialogFocus, restoreDialogFocus, topmostDialog, type DialogReturnFocus } from "./dialogFocus";

const mountedDialogs: HTMLElement[] = [];

/** Only visible dialogs registered by the app can own a workspace shortcut. */
export function activeApplicationDialog() {
  return topmostDialog(mountedDialogs);
}

/** Shared modal focus lifecycle: start inside, cycle inside, return to the opener. */
export function useDialogFocusTrap<T extends HTMLElement = HTMLDivElement>(
  onClose: () => void,
  returnFocus?: DialogReturnFocus
) {
  const dialogRef = useRef<T>(null);
  const previousFocusRef = useRef<Element | null | undefined>(undefined);
  const requestedReturnFocusRef = useRef(returnFocus);
  requestedReturnFocusRef.current = returnFocus;
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useLayoutEffect(() => {
    // StrictMode repeats setup/cleanup with the same refs. Never replace the
    // original opener with the initial control focused by the first setup.
    if (previousFocusRef.current === undefined) previousFocusRef.current = document.activeElement;
    const dialog = dialogRef.current;
    if (!dialog) return;
    mountedDialogs.push(dialog);
    if (activeApplicationDialog() === dialog) focusDialogInitialControl(dialog);
    return () => {
      const index = mountedDialogs.indexOf(dialog);
      if (index >= 0) mountedDialogs.splice(index, 1);
      queueMicrotask(() => {
        // React StrictMode may have remounted this same dialog before the task runs.
        if (!mountedDialogs.includes(dialog)) restoreDialogFocus(dialog,
          requestedReturnFocusRef.current ?? (previousFocusRef.current instanceof HTMLElement ? previousFocusRef.current : null), mountedDialogs);
      });
    };
  }, []);

  const onDialogKeyDown = useCallback((event: KeyboardEvent<T>) => {
    const dialog = dialogRef.current;
    if (event.defaultPrevented || !dialog || activeApplicationDialog() !== dialog) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onCloseRef.current();
      return;
    }
    if (event.key !== "Tab") return;
    event.preventDefault();
    event.stopPropagation();
    if (!moveDialogFocus(dialogFocusableElements(dialog), document.activeElement, event.shiftKey)) focusDialogInitialControl(dialog);
  }, []);

  return { dialogRef, onDialogKeyDown };
}
