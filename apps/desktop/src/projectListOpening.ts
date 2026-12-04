/** The backend's answer while it is still opening the project list. It clears by
 * itself once the list is open, so a check that met it can simply run again. */
export function isProjectListOpeningError(error: unknown): boolean {
  const text = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  return text.includes("still opening your project list");
}
