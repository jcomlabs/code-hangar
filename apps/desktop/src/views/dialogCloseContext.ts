import { createContext } from "react";

/**
 * The close action of the modal dialog that some content sits in, or null outside one.
 *
 * Delete, Delete permanently and Remove… show an optional Second opinion slot. When that slot
 * needs Settings (to set up Jev or General AI), opening Settings behind an open modal changes a
 * page the person can't reach. The dialog provides its own Cancel here instead, so the slot can
 * offer "Close this and set up Jev": the person closes the dialog on purpose, sees nothing
 * removed, and only then Settings opens. Nothing here can start or confirm a removal.
 *
 * Returns whether the dialog closed: while a removal runs it can't, and Settings then stays shut.
 */
export const DialogCloseContext = createContext<(() => boolean) | null>(null);
