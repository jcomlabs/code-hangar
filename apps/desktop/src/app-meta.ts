import type { ProjectSummary, SessionDiscoveryCandidate } from "./types";

/** A normalized AI-app identity used for badges and the app filter. */
export interface AppMeta {
  /** Canonical lowercase slug used as the filter value and CSS modifier. */
  slug: string;
  /** Short human label for the badge (e.g. "ChatGPT", "Antigravity"). */
  label: string;
}

interface KnownApp {
  slug: string;
  label: string;
  /** Lowercase substrings that map a raw source/kind string to this app. */
  match: string[];
}

// Order matters: the first entry whose normalized whole-token/phrase match appears
// in the raw value wins. Keep the most specific apps before generic ones.
const KNOWN_APPS: KnownApp[] = [
  // Extension identity must win over its editor host: cursor_cline_tasks is a
  // Cline conversation stored by Cursor, not a Cursor Composer conversation.
  { slug: "copilot", label: "Copilot", match: ["copilot"] },
  { slug: "cody", label: "Cody", match: ["cody"] },
  { slug: "continue", label: "Continue", match: ["continue"] },
  { slug: "roo", label: "Roo Code", match: ["roo"] },
  { slug: "cline", label: "Cline", match: ["cline"] },
  { slug: "kilo", label: "Kilo Code", match: ["kilo"] },
  { slug: "opencode", label: "OpenCode", match: ["opencode"] },
  { slug: "omp", label: "Oh My Pi", match: ["oh my pi", "omp"] },
  // Keep the `codex` slug as the stable on-disk/filter identity. ChatGPT is the
  // current user-facing product label for that local workspace and session store.
  { slug: "codex", label: "ChatGPT", match: ["codex", "chatgpt"] },
  { slug: "claude", label: "Claude", match: ["claude"] },
  { slug: "cursor", label: "Cursor", match: ["cursor"] },
  { slug: "antigravity", label: "Antigravity", match: ["antigravity", "gemini"] },
  { slug: "hermes", label: "Hermes", match: ["hermes", "nemoclaw"] },
  { slug: "openclaw", label: "OpenClaw", match: ["openclaw"] },
  // Copilot, Cline, Roo Code, Continue, Kilo Code, Cody, OpenClaw, Zed, Windsurf, VS Code
  // (and Insiders) and VSCodium (above and below) were switched off on 27 Nov 2026 and are
  // no longer found or listed (RETIRED_APPS in hangar-discovery).
  // Their names stay here only so a record saved by an older version still names its app
  // instead of showing "Other". Gemini CLI never had its own badge (it maps to Antigravity).
  { slug: "zed", label: "Zed", match: ["zed"] },
  { slug: "windsurf", label: "Windsurf", match: ["windsurf"] },
  { slug: "vscode", label: "VS Code", match: ["vscode", "vs code", "visual studio code"] },
  { slug: "vscodium", label: "VSCodium", match: ["vscodium"] },
  // Not an AI app Code Hangar understands any more (a launcher for local AI apps, no
  // conversations), and no longer a discovery source. Kept only so a catalog from an older
  // version that recorded a "pinokio_api" source still names it instead of showing "Other".
  { slug: "pinokio", label: "Pinokio", match: ["pinokio"] },
  { slug: "aider", label: "Aider", match: ["aider"] }
];

const OTHER: AppMeta = { slug: "other", label: "Other" };

/** Normalize legacy human-facing labels without changing ids, paths or stores. */
export function displayAppText(raw: string): string {
  return raw.trim().toLocaleLowerCase() === "codex" ? "ChatGPT" : raw;
}

/**
 * A conversation store's label in the glossary's words ("AI conversation", never
 * session or transcript): "Claude Code sessions" reads "Claude Code conversations".
 * hangar-discovery already names its stores this way; this also covers labels saved
 * by older versions and labels built at runtime. Display only: never a match key,
 * and never apply it to a path.
 */
export function conversationSourceLabel(raw: string): string {
  return displayAppText(raw).replace(/\b(sessions?|transcripts?)\b/gi, (word) => {
    const plural = /s$/i.test(word) ? "conversations" : "conversation";
    return word[0] === word[0].toUpperCase() ? `C${plural.slice(1)}` : plural;
  });
}

/** The apps Code Hangar reads inside WSL. */
const WSL_APP_SLUGS = ["hermes", "openclaw", "claude", "codex"];

/** Resolve a raw source/kind string to a normalized {slug,label}. */
export function appMeta(raw: string | null | undefined): AppMeta {
  if (!raw) return OTHER;
  // WSL source kinds are wsl_<distro>_<user>_<app>_...: the distro and user are free text
  // (a user called "roo"), so only the last app token names the app. Mirrors
  // session_kind_for_source in hangar-discovery.
  if (/^wsl_/i.test(raw.trim())) {
    const tokens = raw.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean).reverse();
    for (const token of tokens) {
      const app = KNOWN_APPS.find((known) => WSL_APP_SLUGS.includes(known.slug) && known.match.includes(token));
      if (app) return { slug: app.slug, label: app.label };
    }
    return OTHER;
  }
  // Provider ids arrive as labels, snake_case source kinds and slash-separated
  // combined labels. Match whole normalized tokens/phrases: bare `includes("omp")`
  // used to classify unrelated words such as "composer" as Oh My Pi.
  const normalized = ` ${raw.toLowerCase().replace(/[^a-z0-9]+/g, " ").trim()} `;
  for (const app of KNOWN_APPS) {
    if (app.match.some((needle) => normalized.includes(` ${needle.toLowerCase().replace(/[^a-z0-9]+/g, " ").trim()} `))) {
      return { slug: app.slug, label: app.label };
    }
  }
  return OTHER;
}

/** Known provider identities represented by discovery source kinds, deduped in source order. */
export function sourceAppMetas(sourceKinds: readonly string[]): AppMeta[] {
  const map = new Map<string, AppMeta>();
  for (const sourceKind of sourceKinds) {
    const meta = appMeta(sourceKind);
    if (meta.slug !== OTHER.slug && !map.has(meta.slug)) map.set(meta.slug, meta);
  }
  return [...map.values()];
}

/** The owning AI app of a project — its explicit `app`, else inferred from `source`. Used for the badge. */
export function projectAppMeta(project: Pick<ProjectSummary, "app" | "source">): AppMeta {
  return appMeta(project.app ?? project.source);
}

/** Every app a project belongs to (the primary plus any others it's also used in),
 *  deduped by slug. Falls back to the single primary when `apps` is absent. Used for
 *  the app FILTER so a Claude+ChatGPT project is found under both. */
export function projectAppMetas(project: Pick<ProjectSummary, "app" | "source" | "apps">): AppMeta[] {
  const raw = project.apps && project.apps.length > 0 ? project.apps : [project.app ?? project.source];
  const map = new Map<string, AppMeta>();
  for (const value of raw) {
    const meta = appMeta(value);
    if (!map.has(meta.slug)) map.set(meta.slug, meta);
  }
  return [...map.values()];
}

/** The originating AI app of a session — from its kind, else its source. */
export function sessionAppMeta(session: Pick<SessionDiscoveryCandidate, "sessionKind" | "sourceKind">): AppMeta {
  return appMeta(session.sessionKind || session.sourceKind);
}
