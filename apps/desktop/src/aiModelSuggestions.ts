/** Feedback for the existing explicit model-list request; no API or automatic request here. */
export async function loadAiModelSuggestions(load: () => Promise<string[]>) {
  try {
    const models = [...new Set(await load())];
    return {
      models,
      message: models.length
        ? `${models.length} model ${models.length === 1 ? "suggestion is" : "suggestions are"} available. Choose one or type the exact model name.`
        : "Your AI service returned no model names. You can still type the exact model name."
    };
  } catch {
    return {
      models: [] as string[],
      message: "Couldn't load the model list. Check the address and that your AI service is running, then try Refresh models again. You can still type the exact model name."
    };
  }
}
