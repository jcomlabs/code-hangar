import { createContext } from "react";

/** null means the runtime hasn't confirmed whether this copy can change files. */
export const FileActionsHelpContext = createContext<boolean | null>(true);

export function recoveryNavigationHelp(fileActions: boolean | null) {
  if (fileActions === null) return "Check the status of Recovery and see any past activity.";
  if (!fileActions) return "View any past activity. Restore and delete are unavailable in this version.";
  return "Restore files you moved, or delete them permanently.";
}
