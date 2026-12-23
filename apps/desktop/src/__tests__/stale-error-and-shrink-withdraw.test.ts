// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import * as backendMessage from "../backendMessage";
import { scanRootToggleFailureMessage, scanRootToggleMessage } from "../interactionFeedback";
import { SHRINK_PENDING_WITHDRAWN } from "../shrinkSuggestion";

const appText = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const settingsText = readFileSync(new URL("../views/SettingsView.tsx", import.meta.url), "utf8") as string;
const appSource = ts.createSourceFile("App.tsx", appText, ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);
const settingsSource = ts.createSourceFile("SettingsView.tsx", settingsText, ts.ScriptTarget.ES2022, true, ts.ScriptKind.TSX);

function extractLocalCallback<T>(
  sourceFile: ts.SourceFile,
  componentName: string,
  callbackName: string,
  bindings: Record<string, unknown>
): T {
  const component = sourceFile.statements.find(
    (statement): statement is ts.FunctionDeclaration =>
      ts.isFunctionDeclaration(statement) && statement.name?.text === componentName
  );
  const declaration = component?.body?.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .find((candidate) => ts.isIdentifier(candidate.name) && candidate.name.text === callbackName);
  if (!declaration) throw new Error(`Missing ${componentName}.${callbackName}`);
  const { outputText } = ts.transpileModule(`const ${declaration.getText(sourceFile)};`, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext }
  });
  const scope: Record<string, unknown> = { ...backendMessage, ...bindings };
  return new Function(...Object.keys(scope), "useCallback", `${outputText}\nreturn ${callbackName};`)(
    ...Object.values(scope),
    (callback: unknown) => callback
  ) as T;
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("E-1: foldersActionError never leaks outside Settings › Project folders", () => {
  it("guards non-null writes behind activeViewRef and always allows clearing to null", () => {
    const activeViewRef = { current: { primaryView: "overview", settingsView: "folders" } };
    const setFoldersActionErrorState = vi.fn();
    const setFoldersActionError = extractLocalCallback<(message: string | null) => void>(
      appSource,
      "App",
      "setFoldersActionError",
      { activeViewRef, setFoldersActionErrorState }
    );

    setFoldersActionError("Outside settings error");
    expect(setFoldersActionErrorState).not.toHaveBeenCalled();

    activeViewRef.current = { primaryView: "settings", settingsView: "protection" };
    setFoldersActionError("Wrong settings tab error");
    expect(setFoldersActionErrorState).not.toHaveBeenCalled();

    setFoldersActionError(null);
    expect(setFoldersActionErrorState).toHaveBeenCalledWith(null);

    activeViewRef.current = { primaryView: "settings", settingsView: "folders" };
    setFoldersActionError("Visible folders error");
    expect(setFoldersActionErrorState).toHaveBeenLastCalledWith("Visible folders error");
  });

  it("ignores late async rejections after navigating away from Settings › Project folders", async () => {
    const activeViewRef = { current: { primaryView: "settings", settingsView: "folders" } };
    const setFoldersActionErrorState = vi.fn();
    const setFoldersActionError = extractLocalCallback<(message: string | null) => void>(
      appSource,
      "App",
      "setFoldersActionError",
      { activeViewRef, setFoldersActionErrorState }
    );

    // rescanAllRoots
    {
      const scanStartDeferred = deferred<string>();
      const setStatusText = vi.fn();
      const rescanAllRoots = extractLocalCallback<() => Promise<void>>(appSource, "App", "rescanAllRoots", {
        setFoldersActionError,
        roots: [{ id: 1, path: "C:\\Projects\\A", enabled: true }],
        rootIsScanning: () => false,
        setStatusText,
        api: { scanStart: vi.fn(() => scanStartDeferred.promise), scanStatus: vi.fn() },
        performanceMode: "balanced",
        setScanStatus: vi.fn(),
        loadProjectsLite: vi.fn()
      });

      const pending = rescanAllRoots();
      activeViewRef.current = { primaryView: "overview", settingsView: "folders" };
      scanStartDeferred.reject(new Error("database is locked"));
      await pending;

      expect(setFoldersActionErrorState).toHaveBeenCalledTimes(1);
      expect(setFoldersActionErrorState).toHaveBeenCalledWith(null);
      expect(setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("re-scan all project folders"));
    }

    // startRootScan
    {
      setFoldersActionErrorState.mockClear();
      activeViewRef.current = { primaryView: "settings", settingsView: "folders" };
      const scanStartDeferred = deferred<string>();
      const setStatusText = vi.fn();
      const startRootScan = extractLocalCallback<(rootId: number) => Promise<void>>(appSource, "App", "startRootScan", {
        setFoldersActionError,
        beginProject: vi.fn(),
        planJobId: null,
        requestListRemoval: vi.fn(),
        showDemoProjects: false,
        rootIsScanning: () => false,
        setStatusText,
        api: { scanStart: vi.fn(() => scanStartDeferred.promise), scanStatus: vi.fn() },
        performanceMode: "balanced",
        setScanStatus: vi.fn(),
        loadProjectsLite: vi.fn()
      });

      const pending = startRootScan(1);
      activeViewRef.current = { primaryView: "review", settingsView: "folders" };
      scanStartDeferred.reject(new Error("permission denied"));
      await pending;

      expect(setFoldersActionErrorState).toHaveBeenCalledTimes(1);
      expect(setFoldersActionErrorState).toHaveBeenCalledWith(null);
      expect(setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("start the scan"));
    }

    // toggleRoot
    {
      setFoldersActionErrorState.mockClear();
      activeViewRef.current = { primaryView: "settings", settingsView: "folders" };
      const toggleDeferred = deferred<void>();
      const setStatusText = vi.fn();
      const toggleRoot = extractLocalCallback<(root: { id: number; path: string; enabled: boolean }) => Promise<void>>(
        appSource,
        "App",
        "toggleRoot",
        {
          setFoldersActionError,
          rootIsScanning: () => false,
          setStatusText,
          api: { rootsSetEnabled: vi.fn(() => toggleDeferred.promise) },
          scanRootToggleFailureMessage,
          scanRootToggleMessage,
          refreshSideData: vi.fn()
        }
      );

      const pending = toggleRoot({ id: 2, path: "C:\\Projects\\B", enabled: true });
      activeViewRef.current = { primaryView: "settings", settingsView: "appearance" };
      toggleDeferred.reject(new Error("root busy"));
      await pending;

      expect(setFoldersActionErrorState).toHaveBeenCalledTimes(1);
      expect(setFoldersActionErrorState).toHaveBeenCalledWith(null);
      expect(setStatusText).toHaveBeenCalledTimes(1);
    }

    // compactDatabase
    {
      setFoldersActionErrorState.mockClear();
      activeViewRef.current = { primaryView: "settings", settingsView: "folders" };
      const compactDeferred = deferred<void>();
      const setStatusText = vi.fn();
      const setCompactBusy = vi.fn();
      const compactDatabase = extractLocalCallback<() => Promise<void>>(appSource, "App", "compactDatabase", {
        setFoldersActionError,
        roots: [],
        rootIsScanning: () => false,
        setStatusText,
        requestConfirm: vi.fn(async () => true),
        setCompactBusy,
        api: { compactDatabase: vi.fn(() => compactDeferred.promise), restartApp: vi.fn() }
      });

      const pending = compactDatabase();
      activeViewRef.current = { primaryView: "overview", settingsView: "folders" };
      compactDeferred.reject(new Error("disk full"));
      await pending;

      expect(setFoldersActionErrorState).toHaveBeenCalledTimes(1);
      expect(setFoldersActionErrorState).toHaveBeenCalledWith(null);
      expect(setCompactBusy).toHaveBeenLastCalledWith(false);
      expect(setStatusText).toHaveBeenLastCalledWith(expect.stringContaining("shrink Code Hangar's data file"));
    }

    // unregisterRoot
    {
      setFoldersActionErrorState.mockClear();
      activeViewRef.current = { primaryView: "settings", settingsView: "folders" };
      const unregisterDeferred = deferred<void>();
      const setStatusText = vi.fn();
      const unregisterRoot = extractLocalCallback<
        (rootId: number, options?: { alreadyConfirmed?: boolean }) => Promise<void>
      >(appSource, "App", "unregisterRoot", {
        setFoldersActionError,
        beginProject: vi.fn(),
        planJobId: null,
        requestListRemoval: vi.fn(),
        showDemoProjects: false,
        rootIsScanning: () => false,
        roots: [{ id: 3, path: "C:\\Projects\\C", enabled: true }],
        projects: [],
        normalizeProjectRootPath: (value: string) => value.toLowerCase(),
        blockCatalogRemovalForDrafts: () => false,
        yieldToUi: async () => undefined,
        selectedProjectIdRef: { current: null },
        setStatusText,
        setRoots: vi.fn(),
        setProjects: vi.fn(),
        api: {
          rootsUnregister: vi.fn(() => unregisterDeferred.promise),
          projectsList: vi.fn(async () => [])
        },
        listRemovalOutcomeNote: () => "",
        refreshCompletedMutationViews: vi.fn(async () => []),
        refreshSideData: vi.fn(async () => undefined)
      });

      const pending = unregisterRoot(3, { alreadyConfirmed: true });
      activeViewRef.current = { primaryView: "overview", settingsView: "folders" };
      unregisterDeferred.reject(new Error("locked"));
      await pending;

      expect(setFoldersActionErrorState).toHaveBeenCalledTimes(1);
      expect(setFoldersActionErrorState).toHaveBeenCalledWith(null);
      expect(setStatusText).toHaveBeenCalledWith(expect.stringContaining("remove C:\\Projects\\C from Code Hangar"));
    }
  });

  it("clears foldersActionError on every primaryView/settingsView transition (including entering folders)", () => {
    expect(appText).toMatch(
      /useEffect\(\(\) => \{\s*setFoldersActionErrorState\(null\);\s*\}, \[primaryView, settingsView\]\);/
    );
  });
});

describe("E-2: exportRiskReport ignores stale responses after switching project or target", () => {
  it("skips setReportError when an in-flight export rejects after switching project/target", async () => {
    const buildDeferred = deferred<unknown>();
    const riskReportExportSeqRef = { current: 0 };
    const setReportLoading = vi.fn();
    const setReportError = vi.fn();
    const setRiskReport = vi.fn();
    const setStatusText = vi.fn();
    const exportRiskReport = extractLocalCallback<() => Promise<void>>(appSource, "App", "exportRiskReport", {
      riskReportExportSeqRef,
      setReportLoading,
      setReportError,
      setRiskReport,
      setStatusText,
      activeRiskReport: null,
      activeOperationPlan: { target: { nodeId: 10 } },
      performanceMode: "balanced",
      formatBytes: (n: number) => `${n} B`,
      api: {
        riskReportBuild: vi.fn(() => buildDeferred.promise),
        pickReportPath: vi.fn(),
        riskReportExport: vi.fn()
      }
    });

    const pending = exportRiskReport();
    // Simulate user switching project or target while riskReportBuild is awaiting.
    riskReportExportSeqRef.current += 1;
    buildDeferred.reject(new Error("The system cannot find the file specified. (os error 2)"));
    await pending;

    expect(setReportError).toHaveBeenCalledTimes(1);
    expect(setReportError).toHaveBeenCalledWith(null);
    expect(setRiskReport).not.toHaveBeenCalled();
    expect(setReportLoading).toHaveBeenCalledTimes(1);
    expect(setReportLoading).toHaveBeenCalledWith(true);
  });

  it("skips setRiskReport when riskReportExport finishes after switching project/target", async () => {
    const exportCalled = deferred<void>();
    const exportDeferred = deferred<{ path: string; bytesWritten: number }>();
    const riskReportExportSeqRef = { current: 0 };
    const setReportLoading = vi.fn();
    const setReportError = vi.fn();
    const setRiskReport = vi.fn();
    const setStatusText = vi.fn();
    const report = { id: "report-a" };
    const exportRiskReport = extractLocalCallback<() => Promise<void>>(appSource, "App", "exportRiskReport", {
      riskReportExportSeqRef,
      setReportLoading,
      setReportError,
      setRiskReport,
      setStatusText,
      activeRiskReport: report,
      activeOperationPlan: { target: { nodeId: 10 } },
      performanceMode: "balanced",
      formatBytes: (n: number) => `${n} B`,
      api: {
        riskReportBuild: vi.fn(),
        pickReportPath: vi.fn(async () => "C:\\Reports\\a.json"),
        riskReportExport: vi.fn(() => {
          exportCalled.resolve();
          return exportDeferred.promise;
        })
      }
    });

    const pending = exportRiskReport();
    await exportCalled.promise;
    riskReportExportSeqRef.current += 1;
    exportDeferred.resolve({ path: "C:\\Reports\\a.json", bytesWritten: 128 });
    await pending;

    expect(setRiskReport).not.toHaveBeenCalled();
    expect(setStatusText).toHaveBeenCalledWith("Report saved to C:\\Reports\\a.json (128 B).");
    expect(setReportLoading).toHaveBeenCalledTimes(1);
  });

  it("sets reportError and clears loading when the request is still current", async () => {
    const riskReportExportSeqRef = { current: 0 };
    const setReportLoading = vi.fn();
    const setReportError = vi.fn();
    const setRiskReport = vi.fn();
    const setStatusText = vi.fn();
    const exportRiskReport = extractLocalCallback<() => Promise<void>>(appSource, "App", "exportRiskReport", {
      riskReportExportSeqRef,
      setReportLoading,
      setReportError,
      setRiskReport,
      setStatusText,
      activeRiskReport: { id: "report-b" },
      activeOperationPlan: { target: { nodeId: 20 } },
      performanceMode: "balanced",
      formatBytes: (n: number) => `${n} B`,
      api: {
        riskReportBuild: vi.fn(),
        pickReportPath: vi.fn(async () => "C:\\Reports\\b.json"),
        riskReportExport: vi.fn(async () => {
          throw new Error("The system cannot find the file specified. (os error 2)");
        })
      }
    });

    await exportRiskReport();

    expect(setReportError).toHaveBeenLastCalledWith("Couldn't save the report: a file or folder is missing.");
    expect(setReportLoading).toHaveBeenLastCalledWith(false);
  });

  it("invalidates in-flight exports when planTargetNode or selectedProjectId changes", () => {
    expect(appText).toMatch(
      /useEffect\(\(\) => \{\s*riskReportExportSeqRef\.current \+= 1;\s*setReportError\(null\);\s*setReportLoading\(false\);\s*\}, \[planTargetNode\?\.nodeId, selectedProjectId\]\);/
    );
  });
});

describe("E-5: withdrawShrink formats backend errors with backendErrorLine", () => {
  it("uses backendErrorLine instead of raw error.message", async () => {
    expect(settingsText).toContain('import { backendErrorLine } from "../backendMessage";');
    expect(settingsText).toContain('setShrinkPendingNote(backendErrorLine(error, "cancel the scheduled shrink"));');

    const setShrinkWithdrawBusy = vi.fn();
    const setShrinkPending = vi.fn();
    const setShrinkPendingNote = vi.fn();
    const withdrawShrink = extractLocalCallback<() => Promise<void>>(
      settingsSource,
      "SettingsFoldersView",
      "withdrawShrink",
      {
        setShrinkWithdrawBusy,
        setShrinkPending,
        setShrinkPendingNote,
        SHRINK_PENDING_WITHDRAWN,
        api: {
          dataFileShrinkWithdraw: vi.fn(async () => {
            throw new Error("The system cannot find the file specified. (os error 2)");
          })
        }
      }
    );

    await withdrawShrink();

    expect(setShrinkPendingNote).toHaveBeenCalledWith(
      "Couldn't cancel the scheduled shrink: a file or folder is missing."
    );
    expect(setShrinkPendingNote.mock.calls.flat().join(" ")).not.toContain("os error");
    expect(setShrinkWithdrawBusy).toHaveBeenLastCalledWith(false);
  });
});
