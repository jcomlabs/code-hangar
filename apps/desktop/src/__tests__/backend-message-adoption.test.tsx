// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import * as backendMessage from "../backendMessage";
import { technicalDetailsAddSomething } from "../backendMessage";
import { BackendMessageDetails } from "../BackendMessageDetails";
import type { MutationActivityLog } from "../types";
import { recordedBackendMessage } from "../views/FinalRemoveReviewDialog";
import { RecoveryView, recoveryOperationTitle } from "../views/RecoveryView";

// Wave 2 (T4): App.tsx, Recovery and the permanent-delete dialog show backend
// errors through the presenter: a plain headline and what to do next, with the
// backend's exact words kept under Technical details where there is room.

const appText = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const dialogText = readFileSync(new URL("../views/FinalRemoveReviewDialog.tsx", import.meta.url), "utf8") as string;
const app = ts.createSourceFile("App.tsx", appText, ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);

function appCallback<T>(name: string, bindings: Record<string, unknown>): T {
  const component = app.statements.find((statement): statement is ts.FunctionDeclaration => ts.isFunctionDeclaration(statement) && statement.name?.text === "App");
  const declaration = component?.body?.statements.filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .find((candidate) => ts.isIdentifier(candidate.name) && candidate.name.text === name);
  if (!declaration) throw new Error(`Missing App callback ${name}`);
  const { outputText } = ts.transpileModule(`const ${declaration.getText(app)};`, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext }
  });
  const scope: Record<string, unknown> = { ...backendMessage, ...bindings };
  return new Function(...Object.keys(scope), "useCallback", `${outputText}\nreturn ${name};`)(
    ...Object.values(scope), (callback: unknown) => callback
  ) as T;
}

describe("App.tsx adopts the backend-message presenter", () => {
  it("never pastes a raw error message into a sentence", () => {
    expect(appText).toContain('from "./backendMessage"');
    // The old pattern: `Something failed: ${error instanceof Error ? error.message : String(error)}`.
    expect(appText).not.toMatch(/`[^`\n]*\$\{(?:error|refreshError|reason) instanceof Error \? (?:error|refreshError|reason)\.message/);
    expect(appText).not.toMatch(/failed: \$\{/);
    expect(appText).not.toContain("Technical details: ${");
    expect(appText).not.toContain('"Could not explain folder."');
  });

  it("keeps the operation-cancelled protocol exactly as the backend sends it", () => {
    // A cancelled backup is a stop, not a failure: the prefix is parsed, never presented.
    expect(appText).toContain('const cancelled = detail.startsWith("operation cancelled: ");');
    expect(appText).toContain('detail.slice("operation cancelled: ".length)');
  });

  it("turns a Windows error into plain words in the status bar", async () => {
    const setStatusText = vi.fn();
    const copyNodePath = appCallback<(nodeId: number, fallback: string) => Promise<void>>("copyNodePath", {
      api: { nodeFullPath: vi.fn(async () => { throw new Error("The system cannot find the file specified. (os error 2)"); }) },
      copyPath: vi.fn(),
      setStatusText
    });
    await copyNodePath(4, "C:\\synthetic\\a.md");
    expect(setStatusText).toHaveBeenLastCalledWith("Couldn't copy the path: a file or folder is missing.");
    expect(setStatusText.mock.calls.flat().join(" ")).not.toContain("os error");
  });

  it("keeps a stop reading as a stop, never as a failure", async () => {
    const setStatusText = vi.fn();
    const openNodeWithSystem = appCallback<(nodeId: number) => Promise<void>>("openNodeWithSystem", {
      api: { openNodeExternal: vi.fn(async () => { throw "operation cancelled: Opening was cancelled. Nothing changed."; }) },
      setStatusText
    });
    await openNodeWithSystem(4);
    expect(setStatusText).toHaveBeenLastCalledWith("Opening was cancelled.");
    expect(setStatusText.mock.calls.flat().join(" ")).not.toMatch(/Couldn't|operation cancelled/);
  });

  it("keeps the backend's own words when it recognises nothing", async () => {
    const setStatusText = vi.fn();
    const revealNodeWithSystem = appCallback<(nodeId: number) => Promise<void>>("revealNodeWithSystem", {
      api: { revealNodeExternal: vi.fn(async () => { throw new Error("explorer is busy"); }) },
      setStatusText
    });
    await revealNodeWithSystem(4);
    expect(setStatusText).toHaveBeenLastCalledWith("Couldn't show it in File Explorer: explorer is busy.");
  });

  it("keeps what Code Hangar already does on its own, and never adds a contradicting try again", () => {
    // These lines state a fact (an automatic retry, a list still shown, the
    // Re-scan to use). The presenter's own next step must not replace it.
    const error = new Error("sqlite error: database is locked");
    const cases: Array<[string, string]> = [
      ["Couldn't update the scan progress: ", "Code Hangar keeps trying."],
      ["Couldn't show a preview of this item yet: ", "Code Hangar is still reading it in the background."],
      ["Couldn't refresh your AI conversations: ", "The list from last time is shown."],
      ["Couldn't start the scan yet: ", "Use Re-scan on the project."]
    ];
    for (const [opening, fact] of cases) {
      const start = appText.indexOf("`" + opening);
      expect(start, opening).toBeGreaterThan(-1);
      const literal = appText.slice(start, appText.indexOf("`", start + 1) + 1);
      const line = new Function("presentBackendError", "error", `return ${literal};`)(backendMessage.presentBackendError, error) as string;
      expect(line).toBe(`${opening}Code Hangar's data file is busy. ${fact}`);
      expect(line).not.toMatch(/try again/i);
    }
  });
});

describe("recorded backend text in Recovery and the permanent-delete result", () => {
  it("leads with the plain reason and keeps the exact text for Technical details", () => {
    const raw = "file read error: The process cannot access the file because it is being used by another process. (os error 32)";
    const message = recordedBackendMessage(raw);
    expect(message.headline).toBe("A file is in use by another program.");
    expect(message.technical).toBe(raw);
    expect(technicalDetailsAddSomething(message)).toBe(true);
  });

  it("keeps a recorded stop as a stop and plain text as it is", () => {
    const stopped = recordedBackendMessage("operation cancelled: Restore cancelled. Nothing changed.");
    expect(stopped.tone).toBe("stopped");
    expect(stopped.headline).toBe("Restore cancelled.");
    expect(recordedBackendMessage("A file is already at C:\\synthetic\\a.md.").headline).toBe("A file is already at C:\\synthetic\\a.md.");
  });

  it("shows a Past actions error in plain words with the raw text behind Technical details", () => {
    const raw = "file read error: The process cannot access the file because it is being used by another process. (os error 32)";
    const log: MutationActivityLog = {
      enabled: true,
      message: "History loaded.",
      operations: [{ id: 9, kind: "restore", status: "failed", recoveredBytes: null, createdAt: "2026-07-01T21:33:24+00:00", error: raw }],
      items: [],
      backups: [],
      storedEntries: []
    };
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null, mutationActivity: log, mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: null, finalRemovePreviewLoading: false, finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: false, projects: [], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined,
      restoreAllResult: {
        label: "Project A",
        total: 2,
        summary: "Restored 1 of 2 files from Project A.",
        items: [
          { entryId: 1, path: "C:\\synthetic\\a.md", outcome: "restored" },
          { entryId: 2, path: "C:\\synthetic\\b.md", outcome: "unknown", detail: "restore response unavailable" }
        ]
      }
    }));
    expect(html).toContain('<strong class="backend-message-headline">A file is in use by another program.</strong>');
    expect(html).toContain("Technical details");
    expect(html).toContain("(os error 32)");
    expect(html).not.toContain('<small class="scan-error">file read error');
    expect(html).toContain('<strong class="backend-message-headline">Restore response unavailable.</strong>');
  });
});

describe("a move that didn't finish, in Past actions (native QA 2026-09-24)", () => {
  const reason = "cross-volume quarantine/restore is disabled until metadata-complete backup exists";
  const log: MutationActivityLog = {
    enabled: true,
    message: "Past actions loaded.",
    operations: [{ id: 1, kind: "quarantine", status: "failed", recoveredBytes: 0, createdAt: "2026-09-24T19:58:00+00:00", error: reason }],
    items: [{ id: 1, operationId: 1, action: "move", status: "failed", fromPath: "C:\\synthetic\\notes-app\\a.md", toPath: "D:\\synthetic\\recovery\\op-1\\a.md", bytes: 12, detail: reason }],
    backups: [],
    storedEntries: []
  };

  it("is never titled as if the files moved, and says why in plain words", () => {
    expect(recoveryOperationTitle({ kind: "quarantine", status: "failed" })).toBe("Move to a recovery folder · didn't finish");
    expect(recoveryOperationTitle({ kind: "quarantine", status: "done" })).toBe("Moved to a recovery folder");
    expect(recoveryOperationTitle({ kind: "restore", status: "failed" })).toBe("Restore · didn't finish");
    expect(recoveryOperationTitle({ kind: "final_remove", status: "failed" })).toBe("Permanent delete · didn't finish");
    const html = renderToStaticMarkup(createElement(RecoveryView, {
      mutationAvailable: true, mutationMessage: null, mutationActivity: log, mutationBusy: false, finalRemoveExecutionUnknown: false,
      finalRemoveProgress: null, finalRemoveJobId: null, finalRemoveBatchId: null,
      finalRemovePreview: null, finalRemovePreviewLoading: false, finalRemoveUnavailableReason: null, finalRemoveResult: null,
      advancedMode: true, projects: [], appRemovals: [], restoreAppRemoval: async () => undefined,
      refreshMutationActivity: async () => true, runMutationRestore: () => undefined,
      runMutationRestoreElsewhere: () => undefined, onReviewFinalRemove: () => undefined, onStopFinalRemoveBatch: () => undefined,
      onDiscoverProjects: () => undefined, currentFile: null,
      onFileHistoryMutated: () => undefined, setStatusText: () => undefined
    }));
    expect(html).toContain("Move to a recovery folder · didn&#x27;t finish");
    expect(html).not.toContain("<strong>Moved to a recovery folder</strong>");
    expect(html).toContain('<strong class="backend-message-headline">The file would have to move to a different drive.</strong>');
    expect(html).toContain("Choose a folder on the same drive as the files.");
    // The raw reason stays word for word under Technical details.
    expect(html).toContain(reason);
  });

  it("shows each failed file's own reason in Technical details, through the same presenter", () => {
    const view = readFileSync(new URL("../views/RecoveryView.tsx", import.meta.url), "utf8");
    const start = view.indexOf("actionItems.slice(0, TECHNICAL_ACTIVITY_LIMIT)");
    const list = view.slice(start, view.indexOf("</section>", start));
    expect(list).toContain("{item.detail ? <BackendMessageDetails className=\"scan-error\" message={recordedBackendMessage(item.detail)} /> : null}");
  });
});

describe("the permanent-delete dialog error", () => {
  it("presents its error as a permanent-delete failure, in an alert", () => {
    expect(dialogText).toContain('<div className="final-remove-error" role="alert">');
    expect(dialogText).toContain('<BackendMessageDetails className="scan-error" message={error} context={{ action: "delete permanently" }} />');
  });

  it("says nothing was deleted when the check expired, and never hides Don't start it again", () => {
    const expired = renderToStaticMarkup(createElement(BackendMessageDetails, {
      message: "This check is more than 5 minutes old. Nothing was deleted. Close this, press Check again in Recovery, then try again.",
      context: { action: "delete permanently" }
    }));
    expect(expired).toContain("Couldn&#x27;t delete permanently.");
    expect(expired).toContain("Nothing was deleted.");
    expect(expired).toContain("press Check again in Recovery");

    const unknown = renderToStaticMarkup(createElement(BackendMessageDetails, {
      message: "Code Hangar can't confirm how the permanent delete ended: status unavailable. Don't start it again. Press Refresh in Recovery to check.",
      context: { action: "delete permanently" }
    }));
    expect(unknown).toContain('data-tone="unknownOutcome"');
    expect(unknown).toContain("Don&#x27;t start it again.");
    expect(unknown).not.toContain("Couldn&#x27;t delete permanently");
  });
});
