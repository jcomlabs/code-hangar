import { describe, expect, it, vi } from "vitest";
import { loadAiModelSuggestions } from "../aiModelSuggestions";

describe("model suggestion feedback for existing explicit requests", () => {
  it("loads once, deduplicates names and reports the available suggestions", async () => {
    const load = vi.fn(async () => ["model-a", "model-a", "model-b"]);
    const result = await loadAiModelSuggestions(load);
    expect(load).toHaveBeenCalledTimes(1);
    expect(result.models).toEqual(["model-a", "model-b"]);
    expect(result.message).toContain("2 model suggestions are available");
  });
  it("uses singular wording for one name", async () => {
    expect((await loadAiModelSuggestions(async () => ["model-a"])).message).toContain("1 model suggestion is available");
  });
  it("explains an empty list without implying explanations are unavailable", async () => {
    const result = await loadAiModelSuggestions(async () => []);
    expect(result.models).toEqual([]);
    expect(result.message).toContain("service returned no model names");
    expect(result.message).toContain("still type the exact model name");
  });
  it("explains failure without retrying or exposing raw provider error details", async () => {
    const load = vi.fn(async () => { throw new Error("secret request details"); });
    const result = await loadAiModelSuggestions(load);
    expect(load).toHaveBeenCalledTimes(1);
    expect(result.models).toEqual([]);
    expect(result.message).toContain("try Refresh models again");
    expect(result.message).not.toContain("secret request details");
  });
});
