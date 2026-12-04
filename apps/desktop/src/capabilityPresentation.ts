export type CapabilityCheckState = "checking" | "ready" | "unavailable";

/** Capability absence is not the same as an IPC check that has not completed. */
export function fileChangeCapabilityLabel(available: boolean, check: CapabilityCheckState) {
  if (check === "checking") return "Checking whether this version of Code Hangar can change files…";
  if (check === "unavailable") return "Couldn't check whether this version of Code Hangar can change files, so file changes stay off.";
  return available ? "Available after a cleanup check and your confirmation" : "This version of Code Hangar doesn't include file actions";
}
