// Settings › AI assistance has two panels for other AI tools: the Code Hangar CLI and
// Manual setup. Each keeps its own error line, so a failure in one isn't shown in both.

export type AutomationPanel = "cli" | "manual";

export type AutomationPanelErrors = Readonly<Record<AutomationPanel, string | null>>;

/** Sets one panel's error, or both for a load neither panel asked for. */
export function withAutomationPanelError(
  current: AutomationPanelErrors,
  panel: AutomationPanel | "both",
  message: string | null
): AutomationPanelErrors {
  if (panel === "both") return { cli: message, manual: message };
  if (current[panel] === message) return current;
  return { ...current, [panel]: message };
}
