import { afterEach, describe, expect, it, vi } from "vitest";
import { projectAppMetas } from "../app-meta";
import { fixtureApi, REVIEW_DELETE_FIXTURE_OUTCOMES } from "../fixtures";
import type { DeleteCheck, DeleteSummary, OperationPlan, ReviewDeleteMode } from "../types";
import { initialProjectWorkspaceState, projectWorkspaceReducer } from "../useProjectWorkspace";

describe("fixture navigation", () => {
  it("reveals a nested fixture once under its directory, not also at root", async () => {
    const projectId = (await fixtureApi.projectsList())[0].id;
    const tree = await fixtureApi.projectNavTree(projectId);
    const folder = tree.find((entry) => entry.path === "docs")!;
    const file = folder.children.find((entry) => entry.displayName === "overview.md")!;
    let state = projectWorkspaceReducer(initialProjectWorkspaceState, { type: "begin", projectId, generation: 1 });
    const rootPage = await fixtureApi.projectNavChildren(projectId);
    state = projectWorkspaceReducer(state, { type: "root-success", projectId, generation: 1, rootPage, resetExpansion: true });
    const path = await fixtureApi.projectNavPath(projectId, file.nodeId!);
    state = projectWorkspaceReducer(state, { type: "reveal-path", projectId, generation: 1, path });
    state = projectWorkspaceReducer(state, { type: "reveal-path", projectId, generation: 1, path });
    expect(state.treePages.root.items.some((entry) => entry.id === file.id)).toBe(false);
    expect(state.treePages[String(folder.id)].items.filter((entry) => entry.id === file.id)).toHaveLength(1);
    expect(state.expandedTree.has(folder.id)).toBe(true);
  });

  it("returns the same parent chain for tree, children and reveal paths", async () => {
    const projects = await fixtureApi.projectsList();
    let checked = 0;
    for (const project of projects) {
      const tree = await fixtureApi.projectNavTree(project.id);
      const visit = async (items: typeof tree, parents: typeof tree) => {
        for (const item of items) {
          expect(item.parentNavId).toBe(parents.at(-1)?.id ?? null);
          if (item.nodeId != null) {
            const path = await fixtureApi.projectNavPath(project.id, item.nodeId);
            expect(path.map((entry) => entry.id)).toEqual([...parents, item].map((entry) => entry.id));
            expect(path.every((entry) => entry.children.length === 0)).toBe(true);
            const page = await fixtureApi.projectNavChildren(project.id, item.parentNavId, 200, 0);
            expect(page.items.find((entry) => entry.id === item.id)?.parentNavId).toBe(item.parentNavId);
            checked++;
          }
          await visit(item.children, [...parents, item]);
        }
      };
      await visit(tree, []);
      expect(await fixtureApi.projectNavPath(project.id, 987654321)).toEqual([]);
    }
    expect(checked).toBeGreaterThan(5);
  });

  it("shows one project and scan inventory carrying every fixture provider label", async () => {
    const projects = await fixtureApi.projectsList();
    const project = projects[0];
    expect(project.apps).toEqual(["codex", "claude"]);
    expect(projectAppMetas(project).map((meta) => meta.label)).toEqual(["ChatGPT", "Claude"]);

    const report = await fixtureApi.projectDiscoveryReport();
    const linked = report.sessions.filter((session) => session.linkedRegisteredProjectIds.includes(project.id));
    // Each project's example conversations are exactly the apps its badges name
    // (first-use review, 27 Nov 2026), so the four apps are split across two projects.
    expect(linked.map((session) => session.sessionKind).sort()).toEqual(["ChatGPT", "Claude"]);
    expect(linked.map((session) => session.sourceKind).sort()).toEqual(["claude_code_sessions", "codex_sessions"]);
    const gitProject = projects.find((candidate) => candidate.id === 3)!;
    expect(projectAppMetas(gitProject).map((meta) => meta.label)).toEqual(["OpenCode", "Oh My Pi"]);
    const gitLinked = report.sessions.filter((session) => session.linkedRegisteredProjectIds.includes(gitProject.id));
    expect(gitLinked.map((session) => session.sessionKind).sort()).toEqual(["Oh My Pi", "OpenCode"]);
    expect(report.candidates[0].sourceKinds).toEqual(expect.arrayContaining(["opencode_state", "omp_sessions"]));
  });

  it("limits project candidates and sessions independently", async () => {
    const report = await fixtureApi.projectDiscoveryReport(1, 0);
    expect(report.candidates).toHaveLength(1);
    expect(report.sessions.map((session) => session.sessionKind)).toEqual(expect.arrayContaining(["OpenCode", "Oh My Pi"]));
  });

  it("loads projects and context files", async () => {
    const projects = await fixtureApi.projectsList();
    const contexts = await fixtureApi.projectContextFiles(projects[0].id);

    expect(projects.length).toBeGreaterThan(0);
    expect(contexts.map((file) => file.displayName)).toContain("README.md");
    expect(contexts[0].displayName).toBe("README.md");
  });

  it("quick open finds context files", async () => {
    const results = await fixtureApi.quickOpen("agents");

    expect(results[0].label).toBe("AGENTS.md");
  });

  it("quick open combines file and project terms in any order", async () => {
    const projects = await fixtureApi.projectsList();
    const project = projects[0];

    for (const query of [`README ${project.name}`, `${project.name} README`]) {
      const results = await fixtureApi.quickOpen(query);
      expect(results.some((result) => result.projectId === project.id && result.path === "README.md")).toBe(true);
    }
  });

  it("pages tree children and exposes scan job root metadata", async () => {
    const projects = await fixtureApi.projectsList();
    const rootPage = await fixtureApi.projectNavChildren(projects[0].id, null, 20, 0);
    const docs = rootPage.items.find((item) => item.path === "docs");

    expect(rootPage.items.length).toBeGreaterThan(0);
    expect(docs?.itemKind).toBe("directory");

    const jobId = await fixtureApi.scanStart([42]);
    const status = await fixtureApi.scanStatus(jobId);

    expect(status.jobId).toBe(jobId);
    expect(status.rootIds).toEqual([]);
    expect(status.rootPaths).toEqual([]);
  });

  it("explains fixture folders without overstating ownership", async () => {
    const projects = await fixtureApi.projectsList();
    const rootPage = await fixtureApi.projectNavChildren(projects[0].id, null, 20, 0);
    const docs = rootPage.items.find((item) => item.path === "docs");

    expect(docs).toBeDefined();
    const explanation = await fixtureApi.folderExplanation(docs!.id);

    expect(explanation?.classification).toBe("documentation-context");
    expect(explanation?.confidence).toBe("medium");
    expect(explanation?.summary).toContain("example folder");
  });

  it("exposes local markdown relationships", async () => {
    const projects = await fixtureApi.projectsList();
    const readme = (await fixtureApi.quickOpen("README.md")).find((item) => item.projectId === projects[0].id && item.path === "README.md");
    const overview = (await fixtureApi.quickOpen("overview")).find((item) => item.projectId === projects[0].id && item.path === "docs/overview.md");

    expect(readme).toBeDefined();
    expect(overview).toBeDefined();

    const readmeRelationships = await fixtureApi.nodeRelationships(readme!.projectId, readme!.nodeId);
    const overviewRelationships = await fixtureApi.nodeRelationships(overview!.projectId, overview!.nodeId);

    expect(readmeRelationships.projectId).toBe(readme!.projectId);
    expect(readmeRelationships.outgoing.some((relationship) => relationship.nodeId === overview!.nodeId)).toBe(true);
    expect(overviewRelationships.incoming.some((relationship) => relationship.nodeId === readme!.nodeId)).toBe(true);
    expect(readmeRelationships.issues.some((issue) => issue.kind === "unresolved_markdown_link" && issue.target === "missing-note.md")).toBe(true);
  });

  it("lists unreferenced asset candidates without cleanup actions", async () => {
    const orphans = await fixtureApi.graphOrphans();

    expect(orphans.candidates.some((candidate) => candidate.path === "assets/unused.png")).toBe(true);
    expect(orphans.candidates.some((candidate) => candidate.path === "docs/diagram.png")).toBe(false);
    expect(orphans.candidates.every((candidate) => candidate.reason.includes("no known links"))).toBe(true);
  });

  it("supports explicit orphan search modes and filters", async () => {
    const assets = await fixtureApi.orphanAssetCandidates({ minSizeBytes: 0, assetKind: "image", minConfidence: "Medium" });
    const lost = await fixtureApi.lostProjectCandidates({ minSizeBytes: 0, stalePreset: "forgotten", signals: ["no_recent_opens"], keyword: "fixture" });
    const unused = assets.candidates.find((candidate) => candidate.path === "assets/unused.png");

    expect(assets.candidates.some((candidate) => candidate.path === "assets/unused.png")).toBe(true);
    expect(lost.candidates.length).toBeGreaterThan(0);
    expect(lost.candidates.every((candidate) => candidate.signals.includes("no_recent_opens"))).toBe(true);
    expect(lost.candidates.every((candidate) => candidate.signals.includes("keyword_match"))).toBe(true);

    expect(unused).toBeDefined();
    const status = await fixtureApi.nodeOrphanStatus(unused!.projectId, unused!.nodeId);
    expect(status.projectId).toBe(unused!.projectId);
    expect(status.evaluated).toBe(true);
    expect(status.isCandidate).toBe(true);
  });

  it("lists duplicate candidates without cleanup actions", async () => {
    const duplicates = await fixtureApi.duplicateCandidates({ minSizeBytes: 1, fileKind: "data" });
    const group = duplicates.groups.find((candidate) => candidate.members.some((member) => member.path === "assets/copy-a.dat"));

    expect(group).toBeDefined();
    expect(group?.confidence).toBe("Medium");
    expect(group?.reason).toContain("Compare every byte to be sure");
    expect(group?.members.map((member) => member.path)).toEqual(["assets/copy-a.dat", "assets/copy-b.dat"]);

    const currentFile = group!.members.find((member) => member.path === "assets/copy-a.dat");
    const currentFileDuplicates = await fixtureApi.duplicateCandidates({ minSizeBytes: 1, fileKind: "data", currentFileNodeId: currentFile!.nodeId });
    expect(currentFileDuplicates.groups).toHaveLength(1);
    expect(currentFileDuplicates.groups[0].members.map((member) => member.path)).toEqual(["assets/copy-a.dat", "assets/copy-b.dat"]);
  });

  it("filters document search explicitly", async () => {
    const result = await fixtureApi.searchDocuments({ query: "code hangar", indexedKind: "context", pathFilter: "README", limit: 1, includeFixtureProjects: true });
    const reorderedTerms = await fixtureApi.searchDocuments({ query: "hangar code", indexedKind: "context", includeFixtureProjects: true });
    const missingRequiredTerm = await fixtureApi.searchDocuments({ query: "code definitelyabsent", indexedKind: "context", includeFixtureProjects: true });
    const legacyZeroLimit = await fixtureApi.searchDocuments({ query: "code hangar", indexedKind: "all", limit: 0 });
    const hiddenFixtures = await fixtureApi.searchDocuments({ query: "code hangar", indexedKind: "all", limit: 10, includeFixtureProjects: false });

    expect(result.hits.length).toBeLessThanOrEqual(1);
    expect(result.durationMs).toBeGreaterThanOrEqual(0);
    expect(reorderedTerms.hits.length).toBeGreaterThan(0);
    expect(missingRequiredTerm.hits).toEqual([]);
    expect(legacyZeroLimit.truncated).toBe(false);
    expect(hiddenFixtures.hits).toEqual([]);
    expect(hiddenFixtures.truncated).toBe(false);
  });

  it("accepts a Windows folder separator and literal filename text in search filters", async () => {
    const filters = { query: "punctuation", pathFilter: " DOCS\\Over ", nameFilter: "view" };
    expect((await fixtureApi.searchDocuments(filters)).hits.map((hit) => hit.path)).toEqual(["docs/overview.md"]);
    expect((await fixtureApi.searchDocuments({ ...filters, nameFilter: "ov_rview" })).hits).toEqual([]);
  });

  it("keeps hidden fixture projects out of every Discover result type", async () => {
    const [orphans, lost, duplicates] = await Promise.all([
      fixtureApi.orphanAssetCandidates({ minSizeBytes: 0, includeFixtureProjects: false }),
      fixtureApi.lostProjectCandidates({ minSizeBytes: 0, includeFixtureProjects: false }),
      fixtureApi.duplicateCandidates({ minSizeBytes: 0, includeFixtureProjects: false })
    ]);

    expect(orphans.candidates).toEqual([]);
    expect(lost.candidates).toEqual([]);
    expect(duplicates.groups).toEqual([]);
  });

  it("blocks sensitive fixture preview", async () => {
    const results = await fixtureApi.quickOpen(".env");
    const preview = await fixtureApi.filePreview(results[0].nodeId, "source");

    expect(preview.state).toBe("blocked");
    expect(preview.source).toBeNull();
  });

  it("offers the currently available action for a hidden example and keeps its contents out of search", async () => {
    const [file] = await fixtureApi.quickOpen(".env");
    const policy = { allowSensitiveReveal: true, relaxNonStrongProtectedPreview: false };
    const preview = await fixtureApi.filePreview(file.nodeId, "source", false, policy, file.projectId);
    expect(preview).toMatchObject({ state: "blocked", source: null });
    expect(preview.blockedReason).toContain("Press Show contents");
    const visible = await fixtureApi.fileReveal(file.nodeId, "source", policy, file.projectId);
    expect(visible.source).toBeTruthy();
    const search = await fixtureApi.searchDocuments({ query: visible.source!, projectId: file.projectId });
    expect(search.hits.some((hit) => hit.nodeId === file.nodeId)).toBe(false);
    const otherProject = await fixtureApi.filePreview(file.nodeId, "source", false, policy, file.projectId + 1);
    expect(otherProject).toMatchObject({ state: "missing", source: null });
  });

  it("reveals non-strong sensitive fixture content only with temporary policy", async () => {
    const results = await fixtureApi.quickOpen(".env");
    const blocked = await fixtureApi.fileReveal(results[0].nodeId, "source");
    const revealed = await fixtureApi.fileReveal(results[0].nodeId, "source", { allowSensitiveReveal: true, relaxNonStrongProtectedPreview: false });

    expect(blocked.state).toBe("blocked");
    expect(revealed.state).toBe("ready");
    expect(revealed.wasRevealed).toBe(true);
    expect(revealed.source).toContain("SECRET");
  });

  it("returns passive git metadata for the git-like fixture", async () => {
    const git = await fixtureApi.projectGitStatus(3);

    expect(git.hasGit).toBe(true);
    expect(git.currentBranch).toBe("main");
    expect(git.originUrl).toContain("example.invalid");
  });

  it("summarizes fixture dashboard metrics", async () => {
    const dashboard = await fixtureApi.dashboardSummary();
    const hiddenDashboard = await fixtureApi.dashboardSummary(false);

    expect(dashboard.totalProjects).toBe(3);
    expect(dashboard.gitProjects).toBe(1);
    expect(dashboard.sensitiveFiles).toBeGreaterThan(0);
    expect(dashboard.adaptersNeedingReview).toBe(0);
    expect(dashboard.staleOrDirty).toContain("Nothing to re-check on disk yet");
    expect(hiddenDashboard).toMatchObject({
      totalProjects: 0,
      totalItems: 0,
      contextFiles: 0,
      indexedDocuments: 0,
      gitProjects: 0
    });
    expect(hiddenDashboard.largestProjects).toEqual([]);
  });

  it("pins and unpins one file membership without affecting another owner", async () => {
    const outer = { nodeId: 101, projectId: 1 };
    const nested = { nodeId: 201, projectId: 2 };
    await fixtureApi.unpinItem(outer.nodeId, "file", outer.projectId);
    await fixtureApi.unpinItem(nested.nodeId, "file", nested.projectId);
    try {
      await fixtureApi.pinItem(outer.nodeId, "file", outer.projectId);
      await fixtureApi.pinItem(nested.nodeId, "file", nested.projectId);
      expect((await fixtureApi.pinnedItemsList()).filter((item) => item.itemKind === "file")).toMatchObject([
        { ...nested, itemKind: "file" },
        { ...outer, itemKind: "file" }
      ]);

      await fixtureApi.unpinItem(outer.nodeId, "file", outer.projectId);
      expect((await fixtureApi.pinnedItemsList()).filter((item) => item.itemKind === "file")).toEqual([
        expect.objectContaining({ ...nested, itemKind: "file" })
      ]);
    } finally {
      await fixtureApi.unpinItem(outer.nodeId, "file", outer.projectId);
      await fixtureApi.unpinItem(nested.nodeId, "file", nested.projectId);
    }
  });

  it("exposes built-in adapters for pre-Phase 2 coverage", async () => {
    const adapters = await fixtureApi.adaptersList();

    expect(adapters.map((adapter) => adapter.name)).toContain("generic_markdown_context");
    expect(adapters.map((adapter) => adapter.name)).toContain("generic_git_project");
    expect(adapters.every((adapter) => adapter.enabled)).toBe(true);
  });
});

// Review & clean › Delete rehearsal (final plan §3, front F4). Example projects:
// 1 "Example docs project" (C:, no private files), 2 "Example with private files"
// (C:, three private files), 3 "Example Git project" (D:, a small Recycle Bin).
describe("fixture Review & clean delete", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  const planFor = (projectId: number) => fixtureApi.operationPlanBuild(projectId, "Delete");

  async function confirmAndStart(check: DeleteCheck, acknowledged = check.mode === "noBackup"): Promise<DeleteSummary> {
    const grant = await fixtureApi.mutationDeleteConfirm({
      previewId: check.previewId!,
      digest: check.digest!,
      mode: check.mode,
      shownCount: check.ready.files,
      acknowledged
    });
    return fixtureApi.mutationDeleteStart({ grant: grant.grant, previewId: check.previewId!, digest: check.digest!, mode: check.mode });
  }

  async function backedUpCheck(plan: OperationPlan, folder = "D:\\Backups\\Example"): Promise<DeleteCheck> {
    const backup = await fixtureApi.mutationBackupStart(plan, folder, "standard", false, false, "fixture-token", "delete");
    return fixtureApi.mutationDeleteCheck(plan, "backupThenDelete", backup.backupId);
  }

  it("reviews a delete that keeps the 3 private files, naming them by last segment only", async () => {
    const check = await fixtureApi.mutationDeleteCheck(await planFor(2), "noBackup");

    expect(check.blocker ?? null).toBeNull();
    expect(check.needsBackup).toBe(false);
    expect(check.kept).toHaveLength(1);
    expect(check.kept[0]).toMatchObject({ reason: "private", count: 3 });
    expect([...check.kept[0].examples].sort()).toEqual([".env", "credentials.json", "token.json"]);
    expect(check.ready).toMatchObject({ files: 1, items: 1 });
    expect(check.ready.bytes).toBeGreaterThan(0);
    expect(check.drives).toEqual([{
      drive: "C:",
      freedBytes: check.ready.bytes,
      recycleBin: expect.objectContaining({ state: "fits" })
    }]);
    expect(check.folderWouldEmpty).toBe(false);
    expect(check.previewId).toMatch(/^fixture-review-delete:[0-9a-f]{64}$/u);
    expect(check.digest).toMatch(/^v2:[0-9a-f]{64}$/u);
    expect(Date.parse(check.expiresAt!) - Date.now()).toBeGreaterThan(4 * 60 * 1000);
  });

  it("reviews a Recycle Bin send with one file too big and a drive that would empty older items", async () => {
    const check = await fixtureApi.mutationDeleteCheck(await planFor(3), "recycleBin");

    const tooBig = check.kept.find((group) => group.reason === "tooBigForRecycleBin");
    expect(tooBig).toMatchObject({ count: 1 });
    expect(tooBig!.examples).toHaveLength(1);
    expect(tooBig!.examples[0]).not.toMatch(/[\\/]/u);
    expect(check.kept.find((group) => group.reason === "private")).toMatchObject({ count: 1, examples: ["config"] });
    expect(check.drives).toHaveLength(1);
    const [drive] = check.drives;
    expect(drive).toMatchObject({ drive: "D:", freedBytes: 0 });
    expect(drive.recycleBin?.state).toBe("wouldEmptyOlder");
    expect(drive.recycleBin?.olderBytes).toBeGreaterThan(0);
    expect(drive.recycleBin!.usedBytes! + check.ready.bytes).toBeGreaterThan(drive.recycleBin!.limitBytes!);

    // The card is disabled for that drive, so the send can't be confirmed.
    await expect(fixtureApi.mutationDeleteConfirm({
      previewId: check.previewId!,
      digest: check.digest!,
      mode: "recycleBin",
      shownCount: check.ready.files,
      acknowledged: false
    })).rejects.toThrow("would make Windows empty about");

    // The other modes still delete the file that is too big for the Recycle Bin.
    const permanent = await fixtureApi.mutationDeleteCheck(await planFor(3), "noBackup");
    expect(permanent.kept.map((group) => group.reason)).toEqual(["private"]);
    expect(permanent.ready.files).toBe(check.ready.files + 1);
    expect(permanent.drives[0].recycleBin?.state).toBe("wouldEmptyOlder");
  });

  it("sends a folder as one Recycle Bin item only when everything in it goes", async () => {
    // A single reviewed file inside docs/ is its own item: docs/ holds other files that stay.
    const overview = (await fixtureApi.quickOpen("overview"))
      .find((item) => item.projectId === 1 && item.path === "docs/overview.md")!;
    const single = await fixtureApi.mutationDeleteCheck(await fixtureApi.operationPlanBuild(overview.nodeId, "Delete"), "recycleBin");
    expect(single.ready).toMatchObject({ files: 1, items: 1 });
    vi.stubGlobal("window", { location: { search: "?acceptanceMutation=fixture&acceptanceDelete=putBack" } });
    const putBack = await confirmAndStart(single);
    expect(putBack.putBack).toEqual({ item: "overview.md", count: 1 });
    expect(putBack).toMatchObject({ doneFiles: 0, recycleItems: 0 });

    // The whole project, which has nothing that stays: every top-level entry is
    // one item (a loose file, or a whole folder).
    vi.unstubAllGlobals();
    const project = await fixtureApi.mutationDeleteCheck(await planFor(1), "recycleBin");
    const topLevel = await fixtureApi.projectNavTree(1);
    expect(topLevel.some((entry) => entry.children.length > 0)).toBe(true);
    expect(project.ready.items).toBe(topLevel.length);
    expect(project.ready.items).toBeLessThan(project.ready.files);
  });

  it("refuses the no-backup confirm without the tick, with another count or another mode", async () => {
    const check = await fixtureApi.mutationDeleteCheck(await planFor(2), "noBackup");
    const request = {
      previewId: check.previewId!,
      digest: check.digest!,
      mode: "noBackup" as const,
      shownCount: check.ready.files,
      acknowledged: false
    };

    await expect(fixtureApi.mutationDeleteConfirm(request)).rejects.toThrow(
      "Tick the box to confirm you understand these files can't be recovered. Nothing was deleted."
    );
    await expect(fixtureApi.mutationDeleteConfirm({ ...request, acknowledged: true, shownCount: check.ready.files + 1 }))
      .rejects.toThrow("The files changed: now 1 file. Nothing was deleted.");
    await expect(fixtureApi.mutationDeleteConfirm({ ...request, acknowledged: true, mode: "recycleBin" }))
      .rejects.toThrow("made for another way of deleting");
    await expect(fixtureApi.mutationDeleteConfirm({ ...request, acknowledged: true, digest: `v2:${"f".repeat(64)}` }))
      .rejects.toThrow("no longer valid");

    // None of the refusals used up the reviewed list.
    const grant = await fixtureApi.mutationDeleteConfirm({ ...request, acknowledged: true });
    expect(grant.grant).toMatch(/^[0-9a-f]{64}$/u);
  });

  it("refuses a reviewed list or grant older than 5 minutes", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-09-24T10:00:00Z"));
    const check = await fixtureApi.mutationDeleteCheck(await planFor(1), "noBackup");
    expect(check.expiresAt).toBe("2026-09-24T10:05:00.000Z");
    const request = { previewId: check.previewId!, digest: check.digest!, mode: "noBackup" as const, shownCount: check.ready.files, acknowledged: true };
    const grant = await fixtureApi.mutationDeleteConfirm(request);

    vi.setSystemTime(new Date("2026-09-24T10:05:01Z"));
    await expect(fixtureApi.mutationDeleteConfirm(request)).rejects.toThrow("more than 5 minutes old. Nothing was deleted.");
    await expect(fixtureApi.mutationDeleteStart({ grant: grant.grant, previewId: request.previewId, digest: request.digest, mode: "noBackup" }))
      .rejects.toThrow("missing, expired or for another list");
  });

  it("spends a grant on its first use, even a refused one, and binds it to its mode and list", async () => {
    const check = await fixtureApi.mutationDeleteCheck(await planFor(1), "noBackup");
    const request = { previewId: check.previewId!, digest: check.digest!, mode: "noBackup" as const, shownCount: check.ready.files, acknowledged: true };
    const start = (grant: string, mode: ReviewDeleteMode = "noBackup", digest = request.digest) =>
      fixtureApi.mutationDeleteStart({ grant, previewId: request.previewId, digest, mode });

    const first = await fixtureApi.mutationDeleteConfirm(request);
    await expect(start(first.grant, "recycleBin")).rejects.toThrow("missing, expired or for another list");
    await expect(start(first.grant)).rejects.toThrow("missing, expired or for another list");

    const second = await fixtureApi.mutationDeleteConfirm(request);
    await expect(start(second.grant, "noBackup", `v2:${"0".repeat(64)}`)).rejects.toThrow("missing, expired or for another list");
    await expect(start("f".repeat(64))).rejects.toThrow("missing, expired or for another list");

    const third = await fixtureApi.mutationDeleteConfirm(request);
    const fourth = await fixtureApi.mutationDeleteConfirm(request);
    await expect(start(third.grant)).resolves.toMatchObject({ mode: "noBackup" });
    // The reviewed list is used up by the start, so a second grant for it can't start again.
    await expect(start(fourth.grant)).rejects.toThrow("already used");
  });

  it("keeps only one reviewed list at a time", async () => {
    const first = await fixtureApi.mutationDeleteCheck(await planFor(1), "noBackup");
    const firstRequest = { previewId: first.previewId!, digest: first.digest!, mode: "noBackup" as const, shownCount: first.ready.files, acknowledged: true };
    const firstGrant = await fixtureApi.mutationDeleteConfirm(firstRequest);

    const second = await fixtureApi.mutationDeleteCheck(await planFor(2), "noBackup");
    expect(second.previewId).not.toBe(first.previewId);
    expect(second.digest).not.toBe(first.digest);
    await expect(fixtureApi.mutationDeleteConfirm(firstRequest)).rejects.toThrow("no longer valid");
    await expect(fixtureApi.mutationDeleteStart({ grant: firstGrant.grant, previewId: first.previewId!, digest: first.digest!, mode: "noBackup" }))
      .rejects.toThrow("already used or replaced");

    // The same list checked again gets a fresh review id, but the digest still names the same files.
    const again = await fixtureApi.mutationDeleteCheck(await planFor(2), "noBackup");
    expect(again.previewId).not.toBe(second.previewId);
    expect(again.digest).toBe(second.digest);
    // Another mode is another list.
    const recycle = await fixtureApi.mutationDeleteCheck(await planFor(2), "recycleBin");
    expect(recycle.digest).not.toBe(again.digest);
  });

  it("stores nothing for a list that can't be deleted", async () => {
    const plan = await planFor(1);
    const blocked: Array<[Partial<OperationPlan>, string]> = [
      [{ planStale: true }, "outOfDate"],
      [{ relationshipEvidenceComplete: false }, "linkCheckRunning"],
      [{ partialFootprint: true }, "notFullyScanned"],
      [{ items: [...plan.items, { ...plan.items[0], itemKind: "symlink" }, { ...plan.items[0], itemKind: "cloudPlaceholder" }] }, "linksOrCloud"]
    ];
    for (const [change, code] of blocked) {
      const check = await fixtureApi.mutationDeleteCheck({ ...plan, ...change }, "noBackup");
      expect(check.blocker?.code).toBe(code);
      expect(check.previewId ?? null).toBeNull();
      expect(check.digest ?? null).toBeNull();
      expect(check.ready).toEqual({ files: 0, folders: 0, bytes: 0, items: 0 });
      expect(check.kept).toEqual([]);
      expect(check.needsBackup).toBe(false);
    }
    const linksOrCloud = await fixtureApi.mutationDeleteCheck({ ...plan, ...blocked[3][0] }, "noBackup");
    expect(linksOrCloud.blocker?.message).toBe("Code Hangar won't delete this list: it contains 1 link and 1 online-only file. Nothing changed.");
  });

  it("returns one summary per mode, and a Back up, then delete check asks for the backup first", async () => {
    const plan = await planFor(1);

    const beforeBackup = await fixtureApi.mutationDeleteCheck(plan, "backupThenDelete");
    expect(beforeBackup).toMatchObject({ mode: "backupThenDelete", needsBackup: true });
    expect(beforeBackup.previewId ?? null).toBeNull();
    expect(beforeBackup.digest ?? null).toBeNull();

    const backedUp = await backedUpCheck(plan);
    expect(backedUp.needsBackup).toBe(false);
    expect(backedUp.backup).toMatchObject({ folder: "D:\\Backups\\Example", coveredFiles: backedUp.ready.files });
    const afterBackup = await confirmAndStart(backedUp);
    expect(afterBackup).toMatchObject({
      mode: "backupThenDelete",
      doneFiles: backedUp.ready.files,
      doneBytes: backedUp.ready.bytes,
      recycleItems: null,
      backup: { id: backedUp.backup!.id, folder: "D:\\Backups\\Example" },
      freedByDrive: [{ drive: "C:", freedBytes: backedUp.ready.bytes }],
      stopped: false,
      outcomeUnknown: false,
      putBack: null
    });

    const recycleCheck = await fixtureApi.mutationDeleteCheck(plan, "recycleBin");
    expect(recycleCheck.ready.items).toBeGreaterThan(1);
    expect(recycleCheck.ready.items).toBeLessThan(recycleCheck.ready.files);
    expect(recycleCheck.drives[0]).toMatchObject({ drive: "C:", freedBytes: 0, recycleBin: { state: "fits" } });
    const sent = await confirmAndStart(recycleCheck);
    expect(sent).toMatchObject({
      mode: "recycleBin",
      doneFiles: recycleCheck.ready.files,
      recycleItems: recycleCheck.ready.items,
      freedByDrive: [],
      backup: null,
      putBack: null
    });
    await expect(fixtureApi.mutationRecycleStatus(sent.operationId)).resolves.toEqual([
      { status: "inRecycleBin", count: recycleCheck.ready.items }
    ]);
    await expect(fixtureApi.mutationRecycleStatus(afterBackup.operationId)).rejects.toThrow("can't find that Recycle Bin send");

    const permanentCheck = await fixtureApi.mutationDeleteCheck(plan, "noBackup");
    const permanent = await confirmAndStart(permanentCheck);
    expect(permanent).toMatchObject({
      mode: "noBackup",
      doneFiles: permanentCheck.ready.files,
      freedByDrive: [{ drive: "C:", freedBytes: permanentCheck.ready.bytes }],
      backup: null
    });
    expect(new Set([afterBackup.operationId, sent.operationId, permanent.operationId]).size).toBe(3);
  });

  it("refuses a backup made for another check, and a delete backup that would copy private files", async () => {
    const plan = await planFor(1);
    const otherBackup = await fixtureApi.mutationBackupStart(await planFor(2), "D:\\Backups", "standard", false, false, "fixture-token", "delete");
    await expect(fixtureApi.mutationDeleteCheck(plan, "backupThenDelete", otherBackup.backupId))
      .rejects.toThrow("That backup wasn't made for this cleanup check. Nothing was deleted.");
    await expect(fixtureApi.mutationDeleteCheck(plan, "backupThenDelete", 1))
      .rejects.toThrow("That backup wasn't made for this cleanup check.");
    await expect(fixtureApi.mutationBackupStart(plan, "D:\\Backups", "standard", false, true, "fixture-token", "delete"))
      .rejects.toThrow("never copies private files");

    // Without a purpose the backup-and-move fixture is unchanged.
    const moveBackup = await fixtureApi.mutationBackupStart(plan, "D:\\Backups", "standard", false, true, "fixture-token");
    expect(moveBackup).toMatchObject({ backupId: 1, itemCount: plan.items.length });

    // A delete backup copies only the files the delete can take.
    const privateProject = await planFor(2);
    const deleteBackup = await fixtureApi.mutationBackupStart(privateProject, "D:\\Backups", "standard", false, false, "fixture-token", "delete");
    const check = await fixtureApi.mutationDeleteCheck(privateProject, "backupThenDelete", deleteBackup.backupId);
    expect(deleteBackup.itemCount).toBe(check.ready.files);
    expect(check.backup?.coveredFiles).toBe(check.ready.files);
  });

  it("ends a rehearsed delete the way ?acceptanceDelete asks", async () => {
    expect(REVIEW_DELETE_FIXTURE_OUTCOMES).toEqual(["completed", "stopped", "failed", "outcomeUnknown", "putBack"]);
    const plan = await planFor(1);
    const run = async (outcome: string, mode: ReviewDeleteMode) => {
      vi.stubGlobal("window", { location: { search: `?acceptanceMutation=fixture&acceptanceDelete=${outcome}` } });
      const check = mode === "backupThenDelete" ? await backedUpCheck(plan) : await fixtureApi.mutationDeleteCheck(plan, mode);
      return { check, summary: await confirmAndStart(check) };
    };

    for (const mode of ["backupThenDelete", "recycleBin", "noBackup"] as const) {
      const stopped = await run("stopped", mode);
      const units = mode === "recycleBin" ? stopped.check.ready.items : stopped.check.ready.files;
      expect(stopped.summary).toMatchObject({ mode, stopped: true, outcomeUnknown: false, failed: [] });
      expect(stopped.summary.doneFiles).toBeGreaterThan(0);
      expect(stopped.summary.doneFiles).toBeLessThan(stopped.check.ready.files);
      if (mode === "recycleBin") expect(stopped.summary.recycleItems).toBe(Math.floor(units / 2));

      const unknown = await run("outcomeUnknown", mode);
      expect(unknown.summary).toMatchObject({ mode, stopped: false, outcomeUnknown: true });
      expect(unknown.summary.doneFiles).toBeLessThan(unknown.check.ready.files);

      const failed = await run("failed", mode);
      expect(failed.summary).toMatchObject({ mode, stopped: false, outcomeUnknown: false });
      expect(failed.summary.failed).toHaveLength(1);
      expect(failed.summary.failed[0]).toMatchObject({ reason: "inUse" });
      expect(failed.summary.doneFiles + failed.summary.failed[0].count).toBe(failed.check.ready.files);
    }

    const putBack = await run("putBack", "recycleBin");
    expect(putBack.summary).toMatchObject({ mode: "recycleBin", stopped: false, outcomeUnknown: false });
    expect(putBack.summary.recycleItems).toBe(Math.floor(putBack.check.ready.items / 2));
    expect(putBack.summary.putBack?.count).toBeGreaterThan(0);
    expect(putBack.summary.putBack?.item).not.toMatch(/[\\/]/u);
    expect(putBack.summary.doneFiles + putBack.summary.putBack!.count).toBeLessThanOrEqual(putBack.check.ready.files);
    // Windows can only put back what it was handed: the other modes end normally.
    const notRecycle = await run("putBack", "noBackup");
    expect(notRecycle.summary).toMatchObject({ putBack: null, stopped: false, doneFiles: notRecycle.check.ready.files });
  });

  it("never changes, empties or unlists an example project", async () => {
    const projectsBefore = await fixtureApi.projectsList();
    const treesBefore = await Promise.all(projectsBefore.map((project) => fixtureApi.projectNavTree(project.id)));
    const summaries: DeleteSummary[] = [];
    for (const project of projectsBefore) {
      const plan = await planFor(project.id);
      for (const mode of ["backupThenDelete", "noBackup", "recycleBin"] as const) {
        const check = mode === "backupThenDelete" ? await backedUpCheck(plan) : await fixtureApi.mutationDeleteCheck(plan, mode);
        expect(check.folderWouldEmpty).toBe(false);
        if (check.ready.files === 0) continue;
        if (check.drives.some((drive) => drive.recycleBin?.state !== "fits") && mode === "recycleBin") continue;
        summaries.push(await confirmAndStart(check));
      }
    }
    expect(summaries.length).toBeGreaterThanOrEqual(6);
    expect(summaries.every((summary) => summary.folderEmpty === false)).toBe(true);
    expect(await fixtureApi.projectsList()).toEqual(projectsBefore);
    expect(await Promise.all(projectsBefore.map((project) => fixtureApi.projectNavTree(project.id)))).toEqual(treesBefore);
  });

  it("checks a picked backup folder before anything is copied", async () => {
    const plan = await planFor(2);
    const inside = await fixtureApi.mutationBackupFolderCheck(plan, "fixture://sensitive-project/backup");
    expect(inside).toMatchObject({ ok: false, refusal: { code: "insideProject" } });
    expect(inside.refusal?.message).toBe(
      "This folder is inside Example with private files, so the backup would be deleted with it. Pick a folder outside the project."
    );

    const windows = await fixtureApi.mutationBackupFolderCheck(plan, "C:\\Windows\\Temp");
    expect(windows).toMatchObject({ ok: false, drive: "C:", refusal: { code: "protectedPlace", message: "Code Hangar doesn't put backups in C:\\Windows. Pick another folder." } });

    // Example docs project needs more than the 1 KB left on the rehearsal E: drive.
    const full = await fixtureApi.mutationBackupFolderCheck(await planFor(1), "E:\\Backups");
    expect(full).toMatchObject({ ok: false, drive: "E:", freeBytes: 1_024, refusal: { code: "notEnoughSpace" } });
    expect(full.neededBytes).toBeGreaterThan(full.freeBytes);
    expect(full.refusal?.message).toMatch(/^E: has 1\.0 KB free, and the backup needs about .+\. Pick another folder\.$/u);

    await expect(fixtureApi.mutationBackupFolderCheck(plan, "C:\\Backups")).resolves.toMatchObject({ ok: true, sameDrive: true, drive: "C:", refusal: null });
    await expect(fixtureApi.mutationBackupFolderCheck(plan, "d:\\Backups")).resolves.toMatchObject({ ok: true, sameDrive: false, drive: "D:", refusal: null });
  });
});
