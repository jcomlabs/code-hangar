// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import {
  LEGACY_LOST_PRESETS_STORAGE_KEY,
  clearLegacyLostPresets,
  createLostPresetSaveQueue,
  mergeLostPresets,
  parseLostPresets,
  readLegacyLostPresetState,
  readLegacyLostPresets,
  type LostPreset
} from "../lostPresets";

const valid: LostPreset = {
  name: "Client archive",
  stalePreset: "custom",
  signals: ["no_context", "keyword_match"],
  keyword: "Client Z",
  minPreset: "100m",
  customMiB: 100,
  includePartial: false
};

describe("saved forgotten-project filter privacy", () => {
  it("accepts only the bounded shape understood by the encrypted backend", () => {
    expect(parseLostPresets(JSON.stringify([valid]))).toEqual([valid]);
    expect(parseLostPresets(JSON.stringify([{ ...valid, signals: ["private_path"] }]))).toEqual([]);
    expect(parseLostPresets(JSON.stringify([{ ...valid, keyword: "x".repeat(513) }]))).toEqual([]);
    expect(parseLostPresets(JSON.stringify([{ ...valid, customMiB: Number.MAX_SAFE_INTEGER }]))).toEqual([]);
    expect(parseLostPresets("not-json")).toEqual([]);
  });

  it("merges a former plaintext record without replacing the encrypted choice", () => {
    const encrypted = [{ ...valid, keyword: "encrypted" }];
    const legacy = [valid, { ...valid, name: "Second filter" }];
    expect(mergeLostPresets(encrypted, legacy)).toEqual([
      encrypted[0],
      { ...valid, name: "Second filter" }
    ]);
  });

  it("reads and clears the legacy key without ever writing plaintext", () => {
    const removeItem = vi.fn();
    const getItem = vi.fn((key: string) => key === LEGACY_LOST_PRESETS_STORAGE_KEY ? JSON.stringify([valid]) : null);
    expect(readLegacyLostPresets({ getItem })).toEqual([valid]);
    clearLegacyLostPresets({ removeItem });
    expect(removeItem).toHaveBeenCalledWith(LEGACY_LOST_PRESETS_STORAGE_KEY);
    expect(readLegacyLostPresetState({ getItem: () => "malformed private client path" })).toEqual({
      present: true,
      presets: []
    });

    const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
    expect(appSource).not.toContain("localStorage.setItem(LOST_PRESETS_STORAGE_KEY");
    expect(appSource).not.toContain('console.error("Unhandled promise rejection:", reason)');
    expect(appSource).not.toContain("event.error ?? event.message");
    expect(appSource).toContain("if (!lostPresetsReady)");
    expect(appSource).toContain("Saving is paused to protect the existing list");

    const discoverSource = readFileSync(new URL("../views/DiscoverView.tsx", import.meta.url), "utf8");
    expect(discoverSource).toContain("disabled={!lostPresetsReady}");
  });

  it("tolerates disabled WebView storage and serializes rapid encrypted saves", async () => {
    expect(readLegacyLostPresets({ getItem: () => { throw new Error("storage disabled"); } })).toEqual([]);
    expect(() => clearLegacyLostPresets({ removeItem: () => { throw new Error("storage disabled"); } })).not.toThrow();

    let releaseFirst!: () => void;
    const firstPending = new Promise<void>((resolve) => { releaseFirst = resolve; });
    const started: string[] = [];
    const save = vi.fn(async (json: string) => {
      started.push(json);
      if (json === "older") await firstPending;
    });
    const queuedSave = createLostPresetSaveQueue(save);
    const older = queuedSave("older");
    const newer = queuedSave("newer");
    await Promise.resolve();
    await Promise.resolve();
    expect(started).toEqual(["older"]);
    releaseFirst();
    await Promise.all([older, newer]);
    expect(started).toEqual(["older", "newer"]);
  });

  it("does not pass render errors or component stacks to diagnostic logs", () => {
    const source = readFileSync(new URL("../ErrorBoundary.tsx", import.meta.url), "utf8");
    expect(source).not.toContain('console.error("Code Hangar caught a render error:", error, info.componentStack)');
    expect(source).toContain("raw details were not logged");
    // The per-panel boundary (UI-8) keeps the same rule.
    expect(source).toContain('console.error("Code Hangar caught a render error in one panel; raw details were not logged.");');
  });
});
