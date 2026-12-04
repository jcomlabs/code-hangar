// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { fixtureApi } from "../fixtures";
import type { FilePreview } from "../types";
import * as previewRefresh from "../previewRefresh";
import { describe, expect, it, vi } from "vitest";

import { refreshUnindexedPreview } from "../previewRefresh";

const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");

describe("preview mode refresh routing", () => {
  it("keeps a cold shell-open preview on the isolated local reader before attachment", async () => {
    const refreshLocal = vi.fn(async (path: string) => `local:${path}`);
    const refreshAttached = vi.fn(async (projectId: number, path: string) => `project:${projectId}:${path}`);

    await expect(refreshUnindexedPreview(-1, "C:\\notes\\cold.md", refreshLocal, refreshAttached))
      .resolves.toBe("local:C:\\notes\\cold.md");
    await expect(refreshUnindexedPreview(0, "C:\\notes\\pending.md", refreshLocal, refreshAttached))
      .resolves.toBe("local:C:\\notes\\pending.md");

    expect(refreshLocal).toHaveBeenCalledTimes(2);
    expect(refreshAttached).not.toHaveBeenCalled();
  });

  it("uses the project-scoped reader only after a positive project id exists", async () => {
    const refreshLocal = vi.fn(async (path: string) => `local:${path}`);
    const refreshAttached = vi.fn(async (projectId: number, path: string) => `project:${projectId}:${path}`);

    await expect(refreshUnindexedPreview(42, "C:\\notes\\attached.md", refreshLocal, refreshAttached))
      .resolves.toBe("project:42:C:\\notes\\attached.md");

    expect(refreshLocal).not.toHaveBeenCalled();
    expect(refreshAttached).toHaveBeenCalledWith(42, "C:\\notes\\attached.md");
  });

  it("wires Rendered/Source mode changes through the guarded refresh route", () => {
    const start = appSource.indexOf("const backendMode = previewMode");
    const end = appSource.indexOf('if (previewMode !== "edit"', start);
    const modeRefresh = appSource.slice(start, end);

    expect(start).toBeGreaterThanOrEqual(0);
    expect(end).toBeGreaterThan(start);
    expect(modeRefresh).toContain("refreshUnindexedPreview(");
    expect(modeRefresh).toContain("api.openLocalFilePreviewFull(path, backendMode, previewPolicy)");
    expect(modeRefresh).toContain("(projectId, path) => api.openTargetPreview(projectId, path, backendMode, previewPolicy)");
    expect(modeRefresh).not.toContain("api.openTargetPreview(preview.projectId");
  });
});

// Run the actual App handler against synthetic state and controllable IPC replies.
function appCallback<T>(name: string, bindings: Record<string, unknown>): T {
  const start = appSource.indexOf(`const ${name} = useCallback`);
  const end = appSource.indexOf("\n  }, [", start);
  if (start < 0 || end < 0) throw new Error(`Missing callback ${name}`);
  const code = appSource.slice(start, end) + "\n  }, []);";
  const { outputText } = ts.transpileModule(code, { compilerOptions: { target: ts.ScriptTarget.ES2022 } });
  const scope = { ...previewRefresh, ...bindings };
  return new Function(...Object.keys(scope), "useCallback", `${outputText}\nreturn ${name};`)(
    ...Object.values(scope), (callback: unknown) => callback
  ) as T;
}

function runModeRefresh(bindings: Record<string, unknown>) {
  const marker = appSource.indexOf("const expectedNodeId = preview.nodeId;");
  const start = appSource.lastIndexOf("useEffect(() => {", marker);
  const end = appSource.indexOf("}, [previewMode, previewPolicy]);", marker);
  if (marker < 0 || end < 0) throw new Error("Missing preview mode/policy effect");
  const body = appSource.slice(start, end) + "}, []);";
  const { outputText } = ts.transpileModule(body, { compilerOptions: { target: ts.ScriptTarget.ES2022 } });
  new Function(...Object.keys(bindings), "useEffect", outputText)(...Object.values(bindings), (effect: () => void) => effect());
}

describe("changing temporary protection while a preview is open", () => {
  it("discards the previous automatic preview before a new read can fail or a cached response can arrive", async () => {
    const [file] = await fixtureApi.quickOpen(".env");
    let current: FilePreview | null = await fixtureApi.filePreview(file.nodeId, "source", false,
      { allowSensitiveReveal: true, relaxNonStrongProtectedPreview: true }, file.projectId);
    expect(current.wasRevealed).toBe(true);
    const selectionSeq = { current: 1 };
    const cache = new Map([["file", current]]);
    const bindings = {
      zoneAllowSensitiveReveal: true, zoneRelaxNonStrongPreview: true, selectionSeq,
      previewCacheRef: { current: cache }, previewSession: null, sessionPreview: null,
      setPreview: (change: (previous: FilePreview | null) => FilePreview | null) => { current = change(current); },
      setZoneAllowSensitiveReveal: vi.fn(), setZoneRelaxNonStrongPreview: vi.fn()
    };
    appCallback<(allow: boolean, auto: boolean) => void>("changePreviewVisibility", bindings)(true, false);
    expect(selectionSeq.current).toBeGreaterThan(1);
    expect(cache.size).toBe(0);
    expect(current).toMatchObject({ nodeId: file.nodeId, projectId: file.projectId, state: "blocked",
      source: null, renderedHtml: null, wasRevealed: false, headings: [], links: [] });
    expect(current?.blockedReason).toContain("Press Show contents");
    const setStatusText = vi.fn();
    const filePreview = vi.fn().mockRejectedValue(new Error("synthetic read failure"));
    const fileReveal = vi.fn();
    runModeRefresh({ preview: current, previewMode: "source", previewPolicy: { allowSensitiveReveal: true },
      selectionSeq, api: { filePreview, fileReveal }, setStatusText, backendErrorLine: () => "Could not refresh preview" });
    await vi.waitFor(() => expect(setStatusText).toHaveBeenCalledWith("Could not refresh preview"));
    expect(fileReveal).not.toHaveBeenCalled();
    expect(filePreview).toHaveBeenCalledWith(file.nodeId, "source", false, expect.any(Object), file.projectId);
    expect(current?.source).toBeNull();
  });

  it("cancels a pending file reveal when its project or its permission changes while confirming", async () => {
    const selectionSeq = { current: 1 };
    const fileReveal = vi.fn();
    const reveal = appCallback<() => Promise<void>>("revealPreview", {
      preview: { nodeId: 1, projectId: 2, displayName: ".env" },
      previewPolicy: { allowSensitiveReveal: true }, previewMode: "source", selectionSeq, api: { fileReveal },
      setRelationships: vi.fn(), setRelationshipsMembership: vi.fn(), setRelationshipsLoading: vi.fn(), setStatusText: vi.fn(), yieldToUi: vi.fn(),
      requestConfirm: async () => { selectionSeq.current++; return true; }
    });
    await reveal();
    expect(fileReveal).not.toHaveBeenCalled();
  });

  it("replaces a revealed conversation with a masked read and stays empty when that read fails", async () => {
    let text: unknown = { revealed: true, text: "private fixture words" };
    const sessionPreviewSeq = { current: 4 };
    const api = { sessionPreview: vi.fn().mockRejectedValue(new Error("fixture unavailable")) };
    const setSessionPreviewError = vi.fn();
    const session = { path: "example/session.jsonl", displayName: "Example session" };
    const load = appCallback<(session: unknown, reveal: boolean) => Promise<void>>("loadSessionPreviewContent", {
      sessionPreviewSeq, api, setSessionPreview: (next: unknown) => { text = next; }, setSessionPreviewError,
      setSessionPreviewLoading: vi.fn(), setSessionPreviewLoadKind: vi.fn(), setSessionRevealing: vi.fn()
    });
    const setPreview = vi.fn();
    const change = appCallback<(allow: boolean, auto: boolean) => void>("changePreviewVisibility", {
      zoneAllowSensitiveReveal: true, zoneRelaxNonStrongPreview: false, selectionSeq: { current: 0 },
      previewCacheRef: { current: new Map() }, previewSession: session, sessionPreview: text, sessionPreviewSeq,
      loadSessionPreviewContent: load, setPreview, setZoneAllowSensitiveReveal: vi.fn(), setZoneRelaxNonStrongPreview: vi.fn()
    });
    change(false, false);
    expect(text).toBeNull();
    expect(sessionPreviewSeq.current).toBeGreaterThan(4);
    expect(api.sessionPreview).toHaveBeenCalledWith(session.path, false, expect.any(Object));
    await vi.waitFor(() => expect(setSessionPreviewError).toHaveBeenCalledWith("fixture unavailable"));
    expect(text).toBeNull();
  });

  it("does not generate a persistent display name from an explicitly revealed conversation", async () => {
    const enrichedSessionDisplayName = vi.fn(() => "Safe title");
    const setSessionTitleOverrides = vi.fn();
    const setSessionPreview = vi.fn();
    const result = { revealed: true, text: "sensitive fixture title" };
    const load = appCallback<(session: unknown, reveal: boolean) => Promise<void>>("loadSessionPreviewContent", {
      sessionPreviewSeq: { current: 1 }, api: { sessionPreview: async () => result }, setSessionPreview,
      enrichedSessionDisplayName, setPreviewSession: vi.fn(), setSessionTitleOverrides, primaryViewRef: { current: "settings" },
      setSessionPreviewLoading: vi.fn(), setSessionPreviewLoadKind: vi.fn(), setSessionRevealing: vi.fn(), setSessionPreviewError: vi.fn()
    });
    await load({ path: "example/session.jsonl", displayName: "Example" }, true);
    expect(setSessionPreview).toHaveBeenCalledWith(result);
    expect(enrichedSessionDisplayName).not.toHaveBeenCalled();
    expect(setSessionTitleOverrides).not.toHaveBeenCalled();
  });

  it("leaves a masked conversation masked when the user declines confirmation", async () => {
    const load = vi.fn();
    const reveal = appCallback<() => Promise<void>>("revealSessionTokens", {
      previewSession: { displayName: "Example" }, sessionPreview: { revealed: false },
      previewPolicy: { allowSensitiveReveal: true }, sessionPreviewSeq: { current: 3 },
      loadSessionPreviewContent: load, requestConfirm: async () => false
    });
    await reveal();
    expect(load).not.toHaveBeenCalled();
  });

  it("ignores a conversation confirmation which outlives its current selection", async () => {
    const sessionPreviewSeq = { current: 3 };
    const load = vi.fn();
    const reveal = appCallback<() => Promise<void>>("revealSessionTokens", {
      previewSession: { displayName: "Example" }, sessionPreview: { truncated: false },
      previewPolicy: { allowSensitiveReveal: true }, sessionPreviewSeq, loadSessionPreviewContent: load,
      requestConfirm: async () => { sessionPreviewSeq.current++; return true; }
    });
    await reveal();
    expect(load).not.toHaveBeenCalled();
  });
});

describe("shell-open preview cache and privacy", () => {
  // 24 Nov review: a file opened from Windows was cached with the policy it was read
  // under, so switching to "choose file by file" mid-open could still serve the body.
  it("caches a shell-open preview only when no privacy change happened and nothing private was shown", () => {
    const start = appSource.indexOf("const openShellFileImmediately = useCallback(");
    const body = appSource.slice(start, appSource.indexOf("const openWorkspaceTab = useCallback(", start));
    expect(body).toContain("const selectionAtStart = selectionSeq.current;");
    expect(body).toContain("selectionSeq.current === selectionAtStart && !nextPreview.wasRevealed");
    // The check is taken before the foreground open bumps the sequence itself.
    expect(body.indexOf("const cacheable")).toBeLessThan(body.indexOf("const openSelectionSeq"));
    expect(body).toContain("if (cacheable) {");
  });
});