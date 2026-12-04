/**
 * Saved forgotten-project filters can contain a client/project name or part of
 * an absolute folder name. Keep them out of WebView localStorage: the desktop
 * backend stores the JSON in the encrypted catalog instead. This module owns
 * strict parsing plus the one-time migration from the former plaintext key.
 */
export const LEGACY_LOST_PRESETS_STORAGE_KEY = "codehangar:lost-project-presets";

export interface LostPreset {
  name: string;
  stalePreset: string;
  signals: string[];
  keyword: string;
  minPreset: string;
  customMiB: number;
  includePartial: boolean;
}

const MAX_PRESETS = 12;
const MAX_NAME_CHARS = 120;
const MAX_KEYWORD_CHARS = 512;
const STALE_PRESETS = new Set(["any", "forgotten", "unfinished", "untracked", "suspicious", "custom"]);
const MIN_PRESETS = new Set(["0", "100m", "1g", "custom"]);
const SIGNALS = new Set([
  "no_recent_opens",
  "no_context",
  "git_absent",
  "name_markers",
  "partial_inventory",
  "keyword_match"
]);

function boundedText(value: unknown, maxChars: number): string | null {
  if (typeof value !== "string") return null;
  const chars = [...value];
  return chars.length <= maxChars ? value : null;
}

function parsePreset(value: unknown): LostPreset | null {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return null;
  const item = value as Record<string, unknown>;
  const name = boundedText(item.name, MAX_NAME_CHARS)?.trim() ?? "";
  const keyword = boundedText(item.keyword, MAX_KEYWORD_CHARS);
  if (!name || keyword === null || typeof item.stalePreset !== "string" || !STALE_PRESETS.has(item.stalePreset)) return null;
  if (typeof item.minPreset !== "string" || !MIN_PRESETS.has(item.minPreset)) return null;
  if (!Number.isSafeInteger(item.customMiB) || Number(item.customMiB) < 0 || Number(item.customMiB) > 16_777_216) return null;
  if (typeof item.includePartial !== "boolean" || !Array.isArray(item.signals)) return null;
  const signals = item.signals.filter((signal): signal is string => typeof signal === "string" && SIGNALS.has(signal));
  if (signals.length !== item.signals.length || new Set(signals).size !== signals.length) return null;
  return {
    name,
    stalePreset: item.stalePreset,
    signals,
    keyword,
    minPreset: item.minPreset,
    customMiB: Number(item.customMiB),
    includePartial: item.includePartial
  };
}

/** Parse only the bounded shape the Rust boundary also accepts. */
export function parseLostPresets(raw: string | null | undefined): LostPreset[] {
  if (!raw) return [];
  try {
    const value: unknown = JSON.parse(raw);
    if (!Array.isArray(value)) return [];
    const parsed: LostPreset[] = [];
    const names = new Set<string>();
    for (const candidate of value) {
      const preset = parsePreset(candidate);
      if (!preset || names.has(preset.name)) continue;
      names.add(preset.name);
      parsed.push(preset);
      if (parsed.length === MAX_PRESETS) break;
    }
    return parsed;
  } catch {
    return [];
  }
}

/** The encrypted/backend copy wins; append only legacy names it does not contain. */
export function mergeLostPresets(encrypted: LostPreset[], legacy: LostPreset[]): LostPreset[] {
  const names = new Set(encrypted.map((preset) => preset.name));
  return [
    ...encrypted,
    ...legacy.filter((preset) => {
      if (names.has(preset.name)) return false;
      names.add(preset.name);
      return true;
    })
  ].slice(0, MAX_PRESETS);
}

export function readLegacyLostPresets(storage: Pick<Storage, "getItem">): LostPreset[] {
  return readLegacyLostPresetState(storage).presets;
}

export interface LegacyLostPresetState {
  present: boolean;
  presets: LostPreset[];
}

/** Preserve key presence separately: malformed plaintext still needs erasure. */
export function readLegacyLostPresetState(storage: Pick<Storage, "getItem">): LegacyLostPresetState {
  try {
    const raw = storage.getItem(LEGACY_LOST_PRESETS_STORAGE_KEY);
    return { present: raw !== null, presets: parseLostPresets(raw) };
  } catch {
    return { present: false, presets: [] };
  }
}

export function clearLegacyLostPresets(storage: Pick<Storage, "removeItem">): void {
  try {
    storage.removeItem(LEGACY_LOST_PRESETS_STORAGE_KEY);
  } catch {
    // A disabled/corrupt WebView store must not turn a successful encrypted
    // save into a failed UI action. The old value can be retried next launch.
  }
}

/**
 * Serialize writes so two quick saves cannot complete out of order and let an
 * older snapshot replace the newer one in the encrypted catalog. A failed
 * write does not poison the queue; the next explicit save still runs.
 */
export function createLostPresetSaveQueue(save: (presetsJson: string) => Promise<void>) {
  let tail: Promise<void> = Promise.resolve();
  return (presetsJson: string): Promise<void> => {
    const next = tail.catch(() => undefined).then(() => save(presetsJson));
    tail = next;
    return next;
  };
}
