// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
const desktopSource = readFileSync(new URL("../../src-tauri/src/main.rs", import.meta.url), "utf8");

function sourceBetween(start: string, end: string) {
  const startIndex = appSource.indexOf(start);
  const endIndex = appSource.indexOf(end, startIndex + start.length);
  expect(startIndex, `missing source marker: ${start}`).toBeGreaterThanOrEqual(0);
  expect(endIndex, `missing source marker: ${end}`).toBeGreaterThan(startIndex);
  return appSource.slice(startIndex, endIndex);
}

describe("project refresh contract", () => {
  it("loads one complete project snapshot after the encrypted startup cache", () => {
    const startup = sourceBetween("const runStartup = async () =>", "void runStartup();");

    expect(startup).toContain("await api.projectsCachedSnapshot()");
    expect(startup.match(/api\.projectsList\(\)/g)).toHaveLength(1);
    expect(startup).not.toContain("api.projectsListLite()");
    expect(startup).not.toContain("Project metadata refresh failed");
  });

  it("drains an Explorer Markdown request before provider-enriched project loading", () => {
    const startup = sourceBetween("const runStartup = async () =>", "void runStartup();");
    const inventoryReadyIndex = startup.indexOf("setInventoryReady(true)");
    const shellDrainIndex = startup.indexOf("await drainShellOpenRequests()", inventoryReadyIndex);
    const projectListIndex = startup.indexOf("await api.projectsList()", inventoryReadyIndex);

    expect(inventoryReadyIndex).toBeGreaterThanOrEqual(0);
    expect(shellDrainIndex).toBeGreaterThan(inventoryReadyIndex);
    expect(projectListIndex).toBeGreaterThan(shellDrainIndex);
    expect(startup).toContain("if (!shellOpenHasPriorityRef.current)");
  });

  it("starts direct shell preview before cached hydration and preserves that newer target", () => {
    const eagerDrainIndex = appSource.indexOf("void drainShellOpenRequests();");
    const startup = sourceBetween("const runStartup = async () =>", "void runStartup();");
    const cachedReadIndex = appSource.indexOf("const cachedProjects = await api.projectsCachedSnapshot()", eagerDrainIndex);
    const cacheHydration = startup.slice(
      startup.indexOf("const cachedProjects = await api.projectsCachedSnapshot()"),
      startup.indexOf("await yieldToUi();", startup.indexOf("const cachedProjects = await api.projectsCachedSnapshot()"))
    );

    expect(eagerDrainIndex).toBeGreaterThanOrEqual(0);
    expect(cachedReadIndex).toBeGreaterThan(eagerDrainIndex);
    expect(cacheHydration).toContain("if (shellOpenHasPriorityRef.current)");
    expect(cacheHydration).toContain("setProjects((current) => {");
    expect(cacheHydration).toContain("current.filter((project) => !cachedIds.has(project.id))");
  });

  it("does not await catalogs or roots before showing the requested shell file", () => {
    const shellOpen = sourceBetween(
      "const previewShellOpenPath = useCallback",
      "const drainShellOpenRequests = useCallback"
    );
    const immediateOpenIndex = shellOpen.indexOf("openedPreview = await openShellFileImmediately(");
    const projectDetailIndex = shellOpen.indexOf("await api.projectGet(target.projectId)");
    const yieldIndex = shellOpen.indexOf("await afterFirstPaint()", immediateOpenIndex);
    const scanStartIndex = shellOpen.indexOf("await api.startOpenTargetScan", immediateOpenIndex);
    const directReadIndex = shellOpen.indexOf("await api.openLocalFilePreview(path, shellPreviewMode(path))");
    const viewerPaintIndex = shellOpen.indexOf("openInViewer({ path: direct.inputPath, firstFrame: direct.preview, resolved: false");
    const inventoryWaitIndex = shellOpen.indexOf("await waitForShellInventory()");
    const inspectionIndex = shellOpen.indexOf("await api.inspectOpenTarget(path)", inventoryWaitIndex);

    expect(immediateOpenIndex).toBeGreaterThanOrEqual(0);
    expect(projectDetailIndex).toBeGreaterThan(immediateOpenIndex);
    expect(yieldIndex).toBeGreaterThan(immediateOpenIndex);
    expect(scanStartIndex).toBeGreaterThan(yieldIndex);
    expect(directReadIndex).toBeGreaterThanOrEqual(0);
    expect(viewerPaintIndex).toBeGreaterThan(directReadIndex);
    expect(inventoryWaitIndex).toBeGreaterThan(viewerPaintIndex);
    expect(inspectionIndex).toBeGreaterThan(inventoryWaitIndex);
    // The Viewer is its own surface now: no provisional project, no ad-hoc root,
    // no Viewer session in the workspace and no temporary-root disposal.
    for (const gone of ["const immediateViewerProject: ProjectSummary", "setShellViewer(", "provisionalSession", "queueShellViewerDisposal", "discardInvestigation", "openLocalFilePreviewFull", "shellViewerRetirementRef"]) {
      expect(shellOpen, gone).not.toContain(gone);
    }
    expect(shellOpen).not.toContain("await closeShellViewerSession");
    expect(shellOpen).not.toContain("await api.projectsListLite()");
    expect(shellOpen).not.toContain("await api.rootsList()");
    expect(shellOpen).toContain("void api.rootsList().then(setRoots)");
    expect(shellOpen).toContain('label: "File open"');
    expect(shellOpen).toContain("shellOpenRequestOwnsFocus(");
    expect(shellOpen).toContain("const base = claimedForeground");
    expect(shellOpen).toContain("const immediateProject: ProjectSummary");
    const reconcileLane = sourceBetween(
      "const reconcileShellOpenPath = useCallback",
      "const drainShellOpenRequests = useCallback"
    );
    const inventoryIndex = reconcileLane.indexOf("await waitForShellInventory()");
    const staleGuardIndex = reconcileLane.indexOf("if (!stillWanted() && !shownInViewer) return;", inventoryIndex);
    const inspectIndex = reconcileLane.indexOf("preInspected ?? await api.inspectOpenTarget(path)");
    const prepareIndex = reconcileLane.indexOf("await api.prepareOpenTarget");
    const scanIndex = reconcileLane.indexOf("await api.startOpenTargetScan");
    expect(staleGuardIndex).toBeGreaterThan(inventoryIndex);
    expect(inspectIndex).toBeGreaterThan(staleGuardIndex);
    expect(prepareIndex).toBeGreaterThan(inspectIndex);
    expect(scanIndex).toBeGreaterThan(prepareIndex);
    const detailIndex = reconcileLane.indexOf("await api.projectGet(target.projectId)");
    const ownershipRecheckIndex = reconcileLane.indexOf("claimedForeground = requestOwnsFocus();", detailIndex);
    const catalogPromotionIndex = reconcileLane.indexOf("setProjects((current) => {", ownershipRecheckIndex);
    const preScanGuardIndex = reconcileLane.indexOf("if (!requestOwnsFocus()) return;", catalogPromotionIndex);
    expect(ownershipRecheckIndex).toBeGreaterThan(detailIndex);
    expect(catalogPromotionIndex).toBeGreaterThan(ownershipRecheckIndex);
    expect(preScanGuardIndex).toBeGreaterThan(catalogPromotionIndex);
    const choiceIndex = reconcileLane.indexOf("await requestShellOpenChoice(inspection, sequence)");
    const choiceGuardIndex = reconcileLane.indexOf("if (!requestOwnsFocus()) return;", choiceIndex);
    const pickerIndex = reconcileLane.indexOf("await api.pickFolder");
    const pickerGuardIndex = reconcileLane.indexOf("if (!requestOwnsFocus()) return;", pickerIndex);
    expect(choiceGuardIndex).toBeGreaterThan(choiceIndex);
    expect(pickerGuardIndex).toBeGreaterThan(pickerIndex);
    expect(prepareIndex).toBeGreaterThan(pickerGuardIndex);
    const previewLane = sourceBetween(
      "const previewShellOpenPath = useCallback",
      "const reconcileShellOpenPath = useCallback"
    );
    expect(previewLane).not.toContain("waitForShellInventory");
    expect(previewLane).not.toContain("prepareOpenTarget");
    expect(previewLane).not.toContain("startOpenTargetScan");
    const directReadGuardIndex = previewLane.indexOf("previewRequestOwnsFocus()");
    const directReadIndexInLane = previewLane.indexOf("await api.openLocalFilePreview");
    const initialSelectionIndex = previewLane.indexOf("const initialSelectionSequence = selectionSeq.current");
    expect(initialSelectionIndex).toBeGreaterThanOrEqual(0);
    expect(initialSelectionIndex).toBeLessThan(directReadIndexInLane);
    expect(previewLane).toContain("initialSelectionSequence,\n      selectionSeq.current");
    expect(directReadGuardIndex).toBeLessThan(directReadIndexInLane);
    // The first frame never carries a relaxed or reveal policy.
    expect(previewLane).not.toContain("openLocalFilePreview(path, shellPreviewMode(path), previewPolicy)");
    // With the list already open, a path in a project goes straight there: one read-only check first.
    const warmIndex = previewLane.indexOf("if (inventoryReadyRef.current) {");
    expect(warmIndex).toBeGreaterThanOrEqual(0);
    expect(previewLane.indexOf("preInspected = await api.inspectOpenTarget(path)", warmIndex)).toBeGreaterThan(warmIndex);
    expect(previewLane.indexOf("preInspected = await api.inspectOpenTarget(path)")).toBeLessThan(directReadIndexInLane);
    const folderOwnershipIndex = shellOpen.indexOf('if (target.targetKind === "folder") claimedForeground = requestOwnsFocus();');
    const projectPromotionIndex = shellOpen.indexOf("setProjects((current) => {", folderOwnershipIndex);
    expect(folderOwnershipIndex).toBeGreaterThanOrEqual(0);
    expect(projectPromotionIndex).toBeGreaterThan(folderOwnershipIndex);

    const immediateHelper = sourceBetween(
      "const openShellFileImmediately = useCallback",
      "const openWorkspaceTab = useCallback"
    );
    expect(immediateHelper).toContain("if (!provisional)");
    expect(immediateHelper).toContain("tab.projectId === -1");
    expect(immediateHelper).toContain("provisional ? current.filter((tab) => tab.projectId !== -1) : current");
    expect(immediateHelper).toContain("current?.projectId !== -1");
    expect(immediateHelper).toContain("transientShellNodeIdsRef.current.delete(`-1:");
    // A mode chosen while the file was checked is kept when it moves to its project.
    expect(immediateHelper).toContain("const requestedMode = modeOverride ?? shellPreviewMode(target.inputPath);");
  });

  it("never registers, scans or prepares anything for a file read in Viewer", () => {
    const reconcileLane = sourceBetween("const reconcileShellOpenPath = useCallback", "const drainShellOpenRequests = useCallback");
    const viewerBranch = reconcileLane.slice(
      reconcileLane.indexOf('if (route === "viewer") {'),
      reconcileLane.indexOf("let openMode: ShellOpenMode")
    );
    expect(viewerBranch).toContain("markViewerResolved(path);");
    expect(viewerBranch.trimEnd().endsWith("return;\n      }")).toBe(true);
    for (const call of ["prepareOpenTarget", "startOpenTargetScan", "filePreview(", "rootsAdd", "discardInvestigation"]) {
      expect(viewerBranch, call).not.toContain(call);
    }
    // No "viewer" mode ever reaches prepareOpenTarget: the folder choice opens Viewer and returns.
    expect(reconcileLane).not.toMatch(/prepareOpenTarget\([^)]*"viewer"/);
    expect(reconcileLane).toContain('let openMode: ShellOpenMode = "known";');
    expect(reconcileLane).toContain('openMode = choice === "manual" ? "manual" : "automatic";');
    const folderViewer = reconcileLane.slice(reconcileLane.indexOf('if (next === "viewer-folder") {'));
    expect(folderViewer.indexOf("openFolderInViewer(inspection.inputPath, sequence);")).toBeGreaterThanOrEqual(0);
    expect(folderViewer.indexOf("return;")).toBeLessThan(folderViewer.indexOf("await api.prepareOpenTarget"));
    // Without the list, the file stays readable and editing stays off.
    expect(reconcileLane).toContain("markViewerListUnavailable();");
  });

  it("hands a path in a project over from Viewer before preparing it, and never scans a paused project", () => {
    const reconcileLane = sourceBetween("const reconcileShellOpenPath = useCallback", "const drainShellOpenRequests = useCallback");
    const handOffIndex = reconcileLane.indexOf("const viewerMode = handOffFromViewer(path, { discardChanges: unsavedInViewer }) ?? handOffFromViewer(inspection.inputPath, { discardChanges: unsavedInViewer });");
    const prepareIndex = reconcileLane.indexOf("await api.prepareOpenTarget");
    expect(handOffIndex).toBeGreaterThanOrEqual(0);
    expect(handOffIndex).toBeLessThan(prepareIndex);
    const pausedIndex = reconcileLane.indexOf("if (scanPaused) {");
    const scanIndex = reconcileLane.indexOf("await api.startOpenTargetScan");
    expect(pausedIndex).toBeGreaterThan(prepareIndex);
    expect(pausedIndex).toBeLessThan(scanIndex);
    expect(reconcileLane.slice(pausedIndex, scanIndex)).toContain("return;");
    expect(reconcileLane.slice(pausedIndex, scanIndex)).toContain("openedProjectStatus(");
    // The discovery refresh sits after the scan, so a paused project never looks up AI conversations either.
    expect(reconcileLane.indexOf("await refreshShellProjectDiscovery()")).toBeGreaterThan(scanIndex);
  });

  it("keeps the mode on screen when the scan's late replacement arrives", () => {
    const reconcileLane = sourceBetween("const reconcileShellOpenPath = useCallback", "const drainShellOpenRequests = useCallback");
    const lateIndex = reconcileLane.indexOf('const lateMode: PreviewMode = previewModeRef.current === "rendered" ? "rendered" : "source";');
    const freshIndex = reconcileLane.indexOf("await api.filePreview(nodeId, lateMode, true, previewPolicy, target.projectId)");
    const guardIndex = reconcileLane.indexOf('const stillSameMode = (previewModeRef.current === "rendered") === (lateMode === "rendered");');
    const replaceIndex = reconcileLane.indexOf("? stillSameMode ? fresh : { ...current, nodeId }");
    expect(lateIndex).toBeGreaterThanOrEqual(0);
    expect(freshIndex).toBeGreaterThan(lateIndex);
    expect(guardIndex).toBeGreaterThan(freshIndex);
    expect(replaceIndex).toBeGreaterThan(guardIndex);
    expect(appSource).toContain("previewModeRef.current = previewMode;");
  });

  it("previews a complete Explorer batch before serial inventory attachment", () => {
    const drain = sourceBetween(
      "const drainShellOpenRequests = useCallback",
      "const updateShellIntegration = useCallback"
    );
    const previewIndex = drain.indexOf("requests.push(await previewShellOpenPath");
    const reconcileIndex = drain.indexOf(".then(() => reconcileShellOpenPath(request))");

    expect(previewIndex).toBeGreaterThanOrEqual(0);
    expect(reconcileIndex).toBeGreaterThan(previewIndex);
    expect(drain).toContain("shellOpenLatestRequestSequenceRef.current = sequence");
    // One Explorer event is one batch; in-app picks go through the same lane.
    expect(drain).toContain("const batchId = shellOpenBatchIdRef.current + 1;");
    expect(drain).toContain("requests.push(await previewShellOpenPath(request.sequence, request.path, batchId));");
    expect(drain).toContain("const picked = inAppOpenQueueRef.current.splice(0);");
    const reconcileLane = sourceBetween("const reconcileShellOpenPath = useCallback", "const drainShellOpenRequests = useCallback");
    expect(reconcileLane).toContain("const stillWanted = () => requestOwnsFocus() || batchOwnership(");
  });

  it("invalidates an old attachment as soon as a newer native event arrives", () => {
    const listener = sourceBetween(
      'void listen("shell-open-available"',
      'void listen<string>("background-scan-started"'
    );

    expect(listener).toContain("shellOpenRequestSequenceRef.current + 1");
    expect(listener.indexOf("shellOpenLatestRequestSequenceRef.current = Math.max")).toBeLessThan(
      listener.indexOf("setShellOpenRevision")
    );
  });

  it("reads the project list once more when the AI apps' own lists say something new", () => {
    const listener = sourceBetween(
      'void listen("project-apps-changed"',
      "// The first read of a shell-supplied file is DB-independent."
    );

    expect(listener).toContain("api.projectsListLite()");
    expect(listener).toContain("projectListOrderRef.current.issue()");
    expect(listener).toContain("projectListOrderRef.current.accept(ticket)");
    // Never over an open Viewer, nor over the list a start over just cleared.
    expect(listener).toContain("resettingRef.current || shellViewerRef.current");
    expect(desktopSource).toContain('app.emit("project-apps-changed", ())');
  });

  it("closes a provisional Viewer locally before attempting a catalog refresh", () => {
    const closeViewer = sourceBetween(
      "const closeShellViewerSession = useCallback",
      "const waitForShellInventory = useCallback"
    );
    const invalidateIndex = closeViewer.indexOf("invalidateShellOpenIntent()");
    const clearSessionIndex = closeViewer.indexOf("setShellViewer(null)", invalidateIndex);
    const clearPreviewIndex = closeViewer.indexOf("setPreview((current) => current");
    const catalogIndex = closeViewer.indexOf("await api.projectsListLite()");

    expect(invalidateIndex).toBeGreaterThanOrEqual(0);
    expect(clearSessionIndex).toBeGreaterThan(invalidateIndex);
    expect(clearPreviewIndex).toBeGreaterThan(clearSessionIndex);
    expect(catalogIndex).toBeGreaterThan(clearPreviewIndex);
    expect(closeViewer).toContain("await api.projectsListLite().catch");
    expect(closeViewer).toContain("const closeStillOwnsUi = () =>");
    expect(closeViewer).not.toContain("selectProject(nextProjectId)");
  });

  it("invalidates provisional tab dismissal and same-project navigation intent", () => {
    const tabs = sourceBetween(
      "const dismissProvisionalShellDestination = useCallback",
      "const copyPath = useCallback"
    );
    const navigation = sourceBetween("const selectProject = useCallback", "const handleProjectSearchKeyDown");
    const workspaceNavigation = sourceBetween("const showProjectWorkspace = useCallback", "const openProjectRecap");

    expect(tabs).toContain("invalidateShellOpenIntent()");
    expect(tabs).toContain("tabs.some((tab) => tab.projectId === -1)");
    expect(tabs).toContain("dismissProvisionalShellDestination()");
    expect(tabs).toContain("project.id !== retiredViewer?.project.id");
    expect(tabs).toContain("root.id !== retiredViewer.rootId");
    expect(navigation).toContain("if (!options?.preserveShellIntent) invalidateShellOpenIntent()");
    expect(workspaceNavigation).toContain("invalidateShellOpenIntent()");
    expect(workspaceNavigation).not.toContain("shellViewerRef.current");
    const overviewNavigation = sourceBetween("const showOverview = useCallback", "const showProjectWorkspace = useCallback");
    const discoverNavigation = sourceBetween("const showDiscover = useCallback", "const focusProjectPicker = useCallback");
    const recoveryNavigation = sourceBetween("const showRecovery = useCallback", "const showSettings = useCallback");
    const settingsNavigation = sourceBetween("const showSettings = useCallback", "const startPaneResize = useCallback");
    expect(overviewNavigation).toContain("if (!options?.preserveShellIntent) invalidateShellOpenIntent()");
    expect(discoverNavigation).toContain("invalidateShellOpenIntent()");
    expect(recoveryNavigation).toContain("invalidateShellOpenIntent()");
    expect(settingsNavigation).toContain("invalidateShellOpenIntent()");
    const duplicateNavigation = sourceBetween("const inspectCurrentFileDuplicates = useCallback", "const buildPreviewPlan = useCallback");
    const reviewNavigation = sourceBetween("const showReview = useCallback", "const selectTourExample = useCallback");
    const sessionNavigation = sourceBetween("const openSession = useCallback", "const revealSessionTokens = useCallback");
    expect(duplicateNavigation).toContain("invalidateShellOpenIntent()");
    expect(reviewNavigation).toContain("invalidateShellOpenIntent()");
    expect(sessionNavigation).toContain("invalidateShellOpenIntent()");
    const sessionBackNavigation = sourceBetween("<SessionCenterView", "<ProjectCenterView");
    const unlinkedBackIndex = sessionBackNavigation.indexOf("} else {", sessionBackNavigation.indexOf("previewSessionProject"));
    expect(sessionBackNavigation.indexOf("invalidateShellOpenIntent()", unlinkedBackIndex)).toBeGreaterThan(unlinkedBackIndex);
    expect(sessionBackNavigation.indexOf("setPreviewSession(null)", unlinkedBackIndex)).toBeGreaterThan(
      sessionBackNavigation.indexOf("invalidateShellOpenIntent()", unlinkedBackIndex)
    );
  });

  it("uses atomic scan ownership and suppresses stale scan completion writes", () => {
    const reconcileLane = sourceBetween("const reconcileShellOpenPath = useCallback", "const drainShellOpenRequests = useCallback");
    const startIndex = reconcileLane.indexOf("await api.startOpenTargetScan");
    const startedHereIndex = reconcileLane.indexOf("scanStartedHere = scanStart.startedHere", startIndex);
    const cancelIndex = reconcileLane.indexOf("if (scanStartedHere && shellScanJobId)", startedHereIndex);
    const waitIndex = reconcileLane.indexOf("await waitForShellOpenScan(jobId)");
    const preReadGuardIndex = reconcileLane.indexOf("if (!requestOwnsFocus()) return;", waitIndex);
    const projectsReadIndex = reconcileLane.indexOf("api.projectsListLite()", preReadGuardIndex);
    const postReadGuardIndex = reconcileLane.indexOf("if (!requestOwnsFocus()) return;", projectsReadIndex);
    const projectsWriteIndex = reconcileLane.indexOf("setProjects(refreshedProjects)", postReadGuardIndex);

    expect(startedHereIndex).toBeGreaterThan(startIndex);
    expect(cancelIndex).toBeGreaterThan(startedHereIndex);
    expect(preReadGuardIndex).toBeGreaterThan(waitIndex);
    expect(projectsReadIndex).toBeGreaterThan(preReadGuardIndex);
    expect(postReadGuardIndex).toBeGreaterThan(projectsReadIndex);
    expect(projectsWriteIndex).toBeGreaterThan(postReadGuardIndex);
  });

  it("refreshes projects once after a scan while retaining deferred detail work", () => {
    const refresh = sourceBetween(
      "const refreshAfterScanFinish = useCallback",
      "const prepareDiscoverScope = useCallback"
    );

    expect(refresh).toContain("await loadProjects();");
    expect(refresh).not.toContain("loadProjectsLite");
    expect(refresh).not.toContain("api.projectsList()");
    expect(refresh).toContain("await refreshSideData();");
    expect(refresh.match(/await yieldToUi\(\);/g)).toHaveLength(2);
    expect(refresh).toContain("await loadDashboardData(true);");
    expect(refresh).toContain("await loadProjectData(selectedProjectId, false);");
  });
});
