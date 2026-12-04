import { useMemo, type ComponentProps } from "react";

import { api } from "../api";
import { reviewDeleteDepsFromApi } from "../reviewDeleteFlow";
import { DeleteFilesDialog } from "./DeleteFilesDialog";

/**
 * The Delete dialog with its production IPC wiring. App loads this lazily, so
 * the dialog and the delete flow stay out of the main chunk. The backup the
 * dialog makes is always for a delete and never includes private files
 * (reviewDeleteDepsFromApi); it never becomes the page's backup for moving.
 */
export default function DeleteFilesHost({
  backupLevel,
  ...props
}: Omit<ComponentProps<typeof DeleteFilesDialog>, "deps"> & { backupLevel: "minimal" | "standard" | "full" }) {
  const deps = useMemo(() => reviewDeleteDepsFromApi(api, backupLevel), [backupLevel]);
  return <DeleteFilesDialog {...props} deps={deps} />;
}
