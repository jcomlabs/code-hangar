// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { documentSearchCriteriaKey, duplicateSearchCriteriaKey, orphanSearchCriteriaKey, resolveProjectPickerInput, retainRunningDuplicateConfirmations, scopeForDiscoveryEntry, scopeForDocumentSearchEntry } from "../documentSearch";
import { candidateFoundFromText, candidateQuickCountLabel, hiddenNoConversationDetail, hiddenNoConversationTitle, showHiddenNoConversationLabel, stableDiscoveryOrder } from "../views/DiscoverView";
import { canRunCurrentProjectScope, canRunDocumentSearch, canSubmitDocumentSearch, confidenceWord, currentProjectScopeLabel, defaultSessionGroupCollapsed, discoverSessionFacts, discoverSessionHelp, DiscoverDuplicatesView, DiscoverProjectDiscoveryView, DiscoverSearchView, documentAdvancedFilterCount, documentHitPathLabel, documentHitSnippet, documentSafeManageProject, duplicateConfirmationGroupKey, duplicateGroupCountLabel, groupDuplicateGroupsForDisplay, groupLostCandidatesForDisplay, hiddenDiscoveryCandidateCount, hiddenDiscoveryCandidateSummary, lostCandidateConfidence, lostCandidateReasons, orphanAssetReason, orphanCandidateFacts, orphanCandidatePathLabel, orphanNotCheckedNotice, orphanResultCountLabel, projectCandidateSignalChips, searchMinPresetForMode, shouldShowLostPresetPicker, type DuplicateConfirmStateMap } from "../views/DiscoverView";
import { discoverySummaryCounts } from "../discoveryCandidates";
import { plainConfidenceLabel } from "../ui";
import type { DuplicateConfirmation, DuplicateGroup, LostProjectCandidate, ProjectDiscoveryCandidate, ProjectDiscoveryReport, SessionDiscoveryCandidate } from "../types";

function session(overrides: Partial<SessionDiscoveryCandidate> = {}): SessionDiscoveryCandidate {
  return {
    path: "C:\\Users\\sample-user\\AppData\\Roaming\\Cursor\\User\\globalStorage\\state.vscdb#cursor-ide-chat=11111111-2222-4333-8444-555555555555",
    displayName: "Order portal",
    sourceKind: "cursor",
    sourceLabel: "Cursor in-IDE conversations",
    sessionKind: "Cursor",
    confidence: "high",
    linkedProjectPaths: ["C:\\Work\\Projects\\SampleFrontend"],
    linkedRegisteredProjectIds: [7],
    association: "registered_project",
    modifiedMs: 1710000000000,
    ...overrides
  };
}

describe("Discover session cards", () => {
  it("keeps long session groups collapsed until the user opens them", () => {
    expect(defaultSessionGroupCollapsed("Cursor", 19)).toBe(true);
    expect(defaultSessionGroupCollapsed("Antigravity", 5)).toBe(false);
    expect(defaultSessionGroupCollapsed("Hermes", 1)).toBe(true);
    // OpenClaw chats join the agent group.
    expect(defaultSessionGroupCollapsed("OpenClaw", 1)).toBe(true);
  });

  it("summarizes linked project paths as compact labels", () => {
    expect(discoverSessionFacts(session())).toEqual(["Project: SampleFrontend"]);
    expect(discoverSessionFacts(session({
      linkedProjectPaths: [
        "C:\\Work\\Projects\\SampleFrontend",
        "C:\\Users\\sample-user\\sample-index",
        "D:\\AI2"
      ]
    }))).toEqual(["Projects: SampleFrontend, sample-index +1"]);
  });

  it("shows a compact no-project fact when no local project path is linked", () => {
    expect(discoverSessionFacts(session({ linkedProjectPaths: [], linkedRegisteredProjectIds: [], association: "loose_session" }))).toEqual(["No project folder"]);
  });

  it("keeps full technical paths in the card help text", () => {
    const candidate = session();
    const help = discoverSessionHelp(candidate);

    expect(help).toContain(candidate.path);
    expect(help).toContain(candidate.linkedProjectPaths[0]);
    expect(help).toContain("Opening it only reads it");
    expect(help).toContain("secrets are hidden");
  });
});

function duplicateGroup(id: number, paths: string[]): DuplicateGroup {
  return {
    id,
    sizeBytes: 128,
    hashPartial: `hash-${id}`,
    confidence: "medium",
    reason: "Same apparent size and first 64 KiB hash.",
    memberCount: paths.length,
    physicalBytes: paths.length * 128,
    footprintPartial: false,
    members: paths.map((path, index) => ({
      nodeId: id * 10 + index,
      projectId: 1,
      projectName: "Fixture",
      path,
      displayName: path.split(/[\\/]/).pop() ?? path,
      physicalBytes: 128,
      footprintPartial: false
    }))
  };
}

function renderDuplicateHistory(group: DuplicateGroup, state: DuplicateConfirmStateMap, matchingCriteria = true) {
  return renderToStaticMarkup(createElement(DiscoverDuplicatesView, {
    duplicateScope: "all",
    setDuplicateScope: () => undefined,
    preview: null,
    duplicateMinPreset: "10m",
    setDuplicateMinPreset: () => undefined,
    duplicateCustomMiB: 10,
    setDuplicateCustomMiB: () => undefined,
    duplicateFileKind: "all",
    setDuplicateFileKind: () => undefined,
    duplicateLimit: 25,
    setDuplicateLimit: () => undefined,
    duplicateLoading: false,
    duplicateSearchError: null,
    loadDuplicateCandidates: () => undefined,
    duplicateHasRun: matchingCriteria,
    duplicateCandidates: matchingCriteria ? { groups: [group], total: 1 } : null,
    advancedMode: true,
    openNode: () => undefined,
    showFileMenu: () => undefined,
    projects: [],
    selectedProjectId: null,
    confirmState: state,
    setConfirmState: () => undefined
  }));
}

describe("Discover duplicate groups", () => {
  it("keeps confirmation identity separate when projects share a physical node id", () => {
    const outer = duplicateGroup(9, ["shared/model.bin", "shared/copy.bin"]);
    const nested = {
      ...outer,
      members: outer.members.map((member) => ({ ...member, projectId: 2 }))
    };

    expect(duplicateConfirmationGroupKey(outer)).not.toBe(duplicateConfirmationGroupKey(nested));
    expect(duplicateConfirmationGroupKey(outer)).toContain("1:90");
    expect(duplicateConfirmationGroupKey(nested)).toContain("2:90");
  });

  it("collapses groups that live entirely inside dependency caches", () => {
    const direct = duplicateGroup(1, ["src/model.bin", ".venv/Lib/site-packages/pkg/model.bin"]);
    const cache = duplicateGroup(2, [
      "C:\\Projects\\App\\.venv\\Lib\\site-packages\\llvmlite\\binding\\llvmlite.dll",
      "C:\\Projects\\Other\\.venv\\Lib\\site-packages\\llvmlite\\binding\\llvmlite.dll"
    ]);

    expect(groupDuplicateGroupsForDisplay([direct, cache])).toEqual({
      directGroups: [direct],
      cacheGroups: [cache]
    });
  });

  it("distinguishes returned groups from all matching groups", () => {
    const shown = duplicateGroup(1, ["src/a.bin", "src/b.bin"]);

    expect(duplicateGroupCountLabel({ groups: [shown], total: 43 }, true, false)).toBe("Showing 1 of 43");
    expect(duplicateGroupCountLabel({ groups: [shown], total: 1 }, true, false)).toBe("1");
    expect(duplicateGroupCountLabel(null, true, true)).toBe("searching…");
    expect(duplicateGroupCountLabel(null, false, false)).toBe("not searched yet");
  });

  it("drops completed confirmations on a fresh search but keeps active jobs reachable", () => {
    expect(retainRunningDuplicateConfirmations({
      completed: { loading: false, result: "stale" },
      running: { loading: true, jobId: "job-1" }
    })).toEqual({
      running: { loading: true, jobId: "job-1" }
    });
  });

  it("renders a completed full-hash confirmation again after the view remounts", () => {
    const group = duplicateGroup(3, ["models/a.gguf", "models/b.gguf"]);
    const confirmation: DuplicateConfirmation = {
      targetNodeId: group.members[0].nodeId,
      confirmedGroups: [{
        fullHash: "full-hash",
        sizeBytes: group.sizeBytes,
        memberCount: group.memberCount,
        reclaimableBytes: group.sizeBytes,
        confidence: "high",
        members: group.members
      }],
      checkedFiles: group.memberCount,
      bytesHashed: group.sizeBytes * group.memberCount,
      reclaimableBytes: group.sizeBytes,
      partial: false
    };
    const confirmState: DuplicateConfirmStateMap = {
      [duplicateConfirmationGroupKey(group)]: { loading: false, result: confirmation }
    };

    const html = renderDuplicateHistory(group, confirmState);
    expect(html).toContain("Compared");
    expect(html).toContain("2 identical files");
    // Identical copies are described by the space they use, never as reclaimable.
    expect(html).toContain("estimated space used only by extra copies");
    expect(html).not.toContain("reclaimable");
    // The page intro (App.tsx) says nothing is moved or deleted; the view adds only what is new.
    expect(html).toContain("Identical files aren&#x27;t always extra: a project may need its own copy.");
    expect(readFileSync(new URL("../App.tsx", import.meta.url), "utf8")).toContain("see where each copy is used. Nothing is moved or deleted here.");
  });

  it("keeps a running comparison cancellable when a new scope hides its group", () => {
    const group = duplicateGroup(3, ["models/a.gguf", "models/b.gguf"]);
    const key = duplicateConfirmationGroupKey(group);
    const job = { loading: true, jobId: "job-1", label: "Fixture · models/a.gguf" };
    const running = { [key]: job };
    const current = renderDuplicateHistory(group, running);
    expect(current).toContain("Finish or stop comparing first");
    expect(current.match(/>Cancel<\/button>/g)).toHaveLength(1);
    const changedScope = renderDuplicateHistory(group, running, false);
    expect(changedScope).toContain("Finish or stop comparing first");
    expect(changedScope).toMatch(/<button(?![^>]*disabled)[^>]*>Cancel<\/button>/);
    expect(changedScope).toContain(job.label);
    expect(renderDuplicateHistory(group, { [key]: { ...job, stopping: true } }, false)).toMatch(
      /<button[^>]*disabled=""[^>]*>Stopping…<\/button>/
    );
    expect(renderDuplicateHistory(group, { [key]: { loading: false } }, false)).not.toContain("Cancel</button>");
  });
});

describe("Discover project candidates", () => {
  it("deduplicates repeated signal labels before applying the chip limit", () => {
    const chips = projectCandidateSignalChips([
      { kind: "session_path", label: "AI session working directory", detail: "Codex session A", confidence: "high" },
      { kind: "session_path", label: "AI session working directory", detail: "Claude session B", confidence: "high" },
      { kind: "recent_activity", label: "Recent local activity", detail: "README.md", confidence: "medium" },
      { kind: "recent_activity", label: "Recent local activity", detail: "package.json", confidence: "medium" },
      { kind: "manifest", label: "Project manifest", detail: "package.json", confidence: "high" },
      { kind: "readme", label: "README project context", detail: "README.md", confidence: "high" }
    ], 3);

    expect(chips.visible.map((chip) => chip.label)).toEqual([
      "AI conversations (2)",
      "Recent activity (2)",
      "Project manifest"
    ]);
    expect(chips.visible[0].help).toContain("2 matching reasons");
    expect(chips.visible[0].help).toContain("How sure: Sure");
    expect(chips.visible[0].help).toContain("Codex session A");
    expect(chips.hiddenCount).toBe(1);
  });

  it("counts each hidden candidate once even when several filters apply", () => {
    expect(hiddenDiscoveryCandidateCount(54, 0)).toBe(54);
    expect(hiddenDiscoveryCandidateCount(3, 5)).toBe(0);
  });
});

describe("Discover document search hits", () => {
  const renderDocumentSearch = ({
    pathFilter = "",
    nameFilter = "",
    limit = 10,
    kind = "context",
    searchRan = false
  }: {
    pathFilter?: string;
    nameFilter?: string;
    limit?: number;
    kind?: "context" | "markdown" | "all";
    searchRan?: boolean;
  } = {}) => renderToStaticMarkup(createElement(DiscoverSearchView, {
    documentQuery: "README",
    setDocumentQuery: () => undefined,
    documentScope: "all",
    setDocumentScope: () => undefined,
    documentProjectInput: "",
    setDocumentProjectInput: () => undefined,
    documentProjectResolution: { kind: "empty", project: null, matches: [] },
    documentKind: kind,
    setDocumentKind: () => undefined,
    documentPathFilter: pathFilter,
    setDocumentPathFilter: () => undefined,
    documentNameFilter: nameFilter,
    setDocumentNameFilter: () => undefined,
    documentLimit: limit,
    setDocumentLimit: () => undefined,
    documentSearching: false,
    runDocumentSearch: () => undefined,
    documentSearchRan: searchRan,
    documentHits: [],
    documentSearchTruncated: false,
    documentSearchDuration: null,
    documentSearchError: null,
    projects: [],
    openDocumentHit: () => undefined,
    showFileMenu: () => undefined,
    selectedProjectId: null,
    showReview: () => undefined
  }));

  it("searches docs only by default, with a notice that opens Include code, and marks code hits", () => {
    const base = {
      documentQuery: "launch",
      setDocumentQuery: () => undefined,
      documentScope: "all" as const,
      setDocumentScope: () => undefined,
      documentProjectInput: "",
      setDocumentProjectInput: () => undefined,
      documentProjectResolution: { kind: "empty" as const, project: null, matches: [] as [] },
      documentKind: "context" as const,
      setDocumentKind: () => undefined,
      documentPathFilter: "",
      setDocumentPathFilter: () => undefined,
      documentNameFilter: "",
      setDocumentNameFilter: () => undefined,
      documentLimit: 10,
      setDocumentLimit: () => undefined,
      documentSearching: false,
      runDocumentSearch: () => undefined,
      documentSearchTruncated: false,
      documentSearchDuration: null,
      documentSearchError: null,
      setSearchLevel: () => undefined,
      projects: [],
      openDocumentHit: () => undefined,
      showFileMenu: () => undefined,
      selectedProjectId: null,
      showReview: () => undefined
    };
    const docsOnly = renderToStaticMarkup(createElement(DiscoverSearchView, { ...base, documentSearchRan: false, documentHits: [] }));
    expect(docsOnly).toContain("Searching project docs only.");
    expect(docsOnly).toContain("Search more…");
    expect(docsOnly).not.toContain("<legend>What to search</legend>");

    const withCode = renderToStaticMarkup(createElement(DiscoverSearchView, {
      ...base,
      searchLevel: "code" as const,
      documentSearchRan: true,
      documentHits: [
        { nodeId: 1, projectId: 7, title: "README.md", path: "README.md", snippet: "launch notes", kind: "doc" as const },
        { nodeId: 2, projectId: 7, title: "main.rs", path: "src/main.rs", snippet: "Line 2: launch();", kind: "code" as const }
      ]
    }));
    // The setting on (or the notice clicked) shows the four depths, this one chosen.
    expect(withCode).toContain("<legend>What to search</legend>");
    expect(withCode).toMatch(/<input type="radio" name="search-level" checked=""\/><span><strong>Docs and code files<\/strong>/);
    expect(withCode).not.toContain("Searching project docs only.");
    expect(withCode).toContain("Found 1 doc and 1 code file.");
    // A code hit has its own icon and colour; a doc keeps the doc icon.
    expect(withCode).toContain('aria-label="Code file"');
    expect(withCode).toContain('aria-label="Project doc"');
    expect(withCode.match(/class="hit-row document-hit-row code-hit-row"/g)).toHaveLength(1);

    const reading = renderToStaticMarkup(createElement(DiscoverSearchView, {
      ...base,
      searchLevel: "code" as const,
      codeSearching: true,
      stopCodeSearch: () => undefined,
      documentSearchRan: true,
      documentHits: []
    }));
    expect(reading).toContain("Reading code files…");
    expect(reading).toContain(">Stop</button>");
    // No "nothing found" while code is still being read.
    expect(reading).not.toContain("contain these words");

    // Cut short with room left in the list: files were left unread, and the page says so
    // instead of saying that no code file has the words.
    const codeResults = (props: { codeSearchTruncated: boolean; documentScope?: "current"; documentLimit?: number; found?: number }) => {
      const { found = 0, ...rest } = props;
      return renderToStaticMarkup(createElement(DiscoverSearchView, {
        ...base,
        ...rest,
        searchLevel: "code" as const,
        selectedProjectId: 7,
        projects: [{ id: 7, name: "Rocket", path: "C:/Rocket", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" as const }],
        documentSearchRan: true,
        documentHits: Array.from({ length: found }, (_, index) => (
          { nodeId: index, projectId: 7, title: "main.rs", path: `src/${index}/main.rs`, snippet: "Line 2: launch();", kind: "code" as const }
        ))
      }));
    };
    const notRead = "Code Hangar didn&#x27;t get to every code file.";
    const cutShort = codeResults({ codeSearchTruncated: true });
    expect(cutShort).toContain(`${notRead} Search one project, or add a folder under More filters.`);
    expect(cutShort).toContain("Nothing found in the files that were read.");
    expect(cutShort).not.toContain("contain these words");
    expect(cutShort).not.toContain("code files were searched");
    expect(codeResults({ codeSearchTruncated: true, found: 2 })).toContain(notRead);
    expect(codeResults({ codeSearchTruncated: true, documentScope: "current" })).toContain(`${notRead} Add a folder under More filters.`);
    // A full list says it shows the first ones; a search that read everything says neither.
    expect(codeResults({ codeSearchTruncated: true, found: 2, documentLimit: 2 })).not.toContain(notRead);
    const complete = codeResults({ codeSearchTruncated: false });
    expect(complete).not.toContain(notRead);
    expect(complete).toContain("No project docs or code files contain these words.");

    const everything = renderToStaticMarkup(createElement(DiscoverSearchView, {
      ...base,
      searchLevel: "everything" as const,
      deepSearching: true,
      stopDeepSearch: () => undefined,
      deepSearchStatus: { jobId: "deep-1", state: "running" as const, phase: "Reading every file in Rocket", filesRead: 12400, bytesRead: 3 * 1024 ** 3, skippedFiles: 0, generatedFoldersSkipped: 0, current: "src/app.ts", elapsedMs: 754_000, hitCount: 3, hits: [], truncated: false, message: null },
      documentSearchRan: true,
      documentHits: [
        { nodeId: -1, projectId: -1, title: "Fix the Recycle Bin", path: "Claude Code", snippet: "…launch…", kind: "conversation" as const, sessionPath: "C:/x.jsonl", deepJobId: "deep-1", deepHitId: 1 },
        { nodeId: -2, projectId: 7, title: "state.vscdb", path: "data/state.vscdb", snippet: "Table t, column c: launch", kind: "database" as const, deepJobId: "deep-1", deepHitId: 2 },
        { nodeId: -3, projectId: 7, title: "index.js", path: "node_modules/pkg/index.js", snippet: "Line 1: launch", kind: "file" as const, deepJobId: "deep-1", deepHitId: 3 }
      ]
    }));
    // The deepest level says first that it can take hours.
    expect(everything).toContain("This can take hours.");
    expect(everything).toContain("private and protected files");
    expect(everything).toContain("Reading every file in Rocket…");
    expect(everything).toContain("12,400 read");
    expect(everything).toContain("12 min");
    expect(everything).toContain(">Stop</button>");
    expect(everything).toContain("Found 0 docs and 3 more results so far.");
    // Each kind has its own icon; a conversation row says which app it is from.
    expect(everything).toContain('aria-label="AI conversation"');
    expect(everything).toContain('aria-label="Database"');
    expect(everything).toContain('aria-label="File"');
    expect(everything).toContain("Claude Code conversation");
    expect(everything).toContain("Show the database state.vscdb (");

    // Generated folders are left out unless ticked, and the reason is spelled out.
    const generatedChoice = renderToStaticMarkup(createElement(DiscoverSearchView, {
      ...base,
      searchLevel: "everything" as const,
      setIncludeGenerated: () => undefined,
      deepSearchStatus: { jobId: "deep-2", state: "done" as const, phase: "Done", filesRead: 900, bytesRead: 1024, skippedFiles: 0, generatedFoldersSkipped: 12, current: null, elapsedMs: 4_000, hitCount: 0, hits: [], truncated: false, message: null },
      documentSearchRan: true,
      documentHits: []
    }));
    expect(generatedChoice).toMatch(/<input type="checkbox"\/><span><strong>Also read generated folders<\/strong>/);
    expect(generatedChoice).toContain("almost always a copy of text written somewhere else");
    expect(generatedChoice).toContain("Left out 12 generated folders (installed libraries, build output, caches).");
    const generatedIn = renderToStaticMarkup(createElement(DiscoverSearchView, {
      ...base,
      searchLevel: "everything" as const,
      includeGenerated: true,
      setIncludeGenerated: () => undefined,
      documentSearchRan: true,
      documentHits: []
    }));
    expect(generatedIn).toContain(", generated folders included, and every AI conversation");
    expect(generatedIn).toContain("Not read: folders outside your projects, files with no text");
    // Off by default, the warning names generated folders among what isn't read.
    expect(generatedChoice).toContain("Not read: folders outside your projects, generated folders, files with no text (images, videos, archives, programs)");
    expect(generatedIn).not.toContain("Left out");
  });

  it("keeps the primary document search path visible and advanced filters collapsed by default", () => {
    const markup = renderDocumentSearch();

    expect(markup).toContain('aria-label="Words to find"');
    expect(markup).toContain("Where to search");
    expect(markup).toContain("Which files");
    expect(markup).toContain('<option value="context" selected="">Project docs (README, AGENTS…)</option>');
    expect(markup).toContain('type="submit"');
    expect(markup).toContain("More filters");
    expect(markup).toMatch(/<details class="advanced-filter-details"><summary/);
  });

  it("opens More filters automatically and summarizes every non-default filter", () => {
    const markup = renderDocumentSearch({ pathFilter: "docs", nameFilter: "AGENTS", limit: 50 });

    expect(documentAdvancedFilterCount(" docs ", " AGENTS ", 50)).toBe(3);
    expect(markup).toMatch(/<details class="advanced-filter-details" open=""><summary/);
    expect(markup).toContain('aria-label="3 more filters active"');
    expect(markup).toContain("3 active");
  });

  it("preserves advanced path, name and limit values inside the disclosure", () => {
    const markup = renderDocumentSearch({ pathFilter: "docs/prompts", nameFilter: "README", limit: 100 });

    expect(markup).toContain('value="docs/prompts"');
    expect(markup).toContain('value="README"');
    expect(markup).toContain('<option value="100" selected="">100</option>');
    expect(documentAdvancedFilterCount("   ", "", 10)).toBe(0);
  });

  it("lets a zero-result search switch between context docs and all Markdown", () => {
    const markup = renderDocumentSearch({ pathFilter: "docs", kind: "context", searchRan: true });

    expect(markup).toContain("No project docs contain these words");
    // An empty result is never presented as proof: it says what isn't searched.
    expect(markup).toContain("Only project docs are searched. Private or protected files, and files not scanned yet, aren&#x27;t searched.");
    expect(markup).toContain("Clear extra filters and search again");
    expect(markup).toContain("Search all Markdown files</button>");
    expect(markup).not.toContain("scanned files");
    const markdown = renderDocumentSearch({ kind: "markdown", searchRan: true });
    expect(markdown).toContain("No Markdown files contain these words.");
    // Said the way the project docs line says it, and never with the word the voice guide retires.
    expect(markdown).toContain("Only Markdown files (.md) are searched. Private or protected files, and files not scanned yet, aren&#x27;t searched.");
    expect(markdown).not.toContain("indexed");
    expect(markdown).toContain("Search project docs</button>");
  });

  it("names the indexed context and Markdown filters and preserves the old context value", () => {
    const markup = renderDocumentSearch();
    const whichFiles = markup.slice(markup.indexOf("Which files"), markup.indexOf("</select>", markup.indexOf("Which files")) + "</select>".length);
    expect(whichFiles).toMatch(/<select>(<option[^>]*>[^<]*<\/option>){2}<\/select>$/);
    expect(whichFiles).toContain('<option value="markdown">All Markdown files (.md)</option>');
    expect(whichFiles).not.toContain('value="all"');
    expect(markup).not.toContain("All scanned files");
    expect(markup).toContain("Code files are searched too only when What to search includes code.");
    // The page intro (App.tsx) names the project docs; the form says it once, in its hover help.
    expect(markup).not.toContain("Only project docs are searched: README");
    expect(markup).toContain("Searches the text, names and folders of your project docs, only when you press Search, and code files too when What to search includes code. Private or protected files are never searched.");
    expect(renderDocumentSearch({ kind: "all" })).toContain('<option value="context" selected="">Project docs (README, AGENTS…)</option>');
    const db = readFileSync(new URL("../../../../crates/hangar-db/src/lib.rs", import.meta.url), "utf8") as string;
    expect(db).toContain("CREATE VIRTUAL TABLE IF NOT EXISTS document_fts USING fts5(\n  node_id UNINDEXED,\n  project_id UNINDEXED,\n  path,\n  title,\n  headings,\n  body\n);");
    expect(db).toContain("AND (?4 != 'context' OR ni.is_context = 1)");
  });

  it("describes Search inside files as a search of project docs everywhere it is offered", () => {
    const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    const nav = readFileSync(new URL("../PrimaryNavigation.tsx", import.meta.url), "utf8") as string;
    const tutorials = readFileSync(new URL("../views/CoreWorkflowTutorials.ts", import.meta.url), "utf8") as string;
    for (const [name, text] of [["App.tsx", app], ["PrimaryNavigation.tsx", nav], ["CoreWorkflowTutorials.ts", tutorials]]) {
      expect(text, name).not.toContain("Search the text inside your project files");
      expect(text, name).not.toContain("To search the text inside files");
      expect(text, name).not.toContain("searches the text of scanned files");
    }
    // One sentence everywhere the page is offered: the palette, the page intro and the nav help.
    const offered = "Search the words inside your project docs, and inside code or AI conversations if you choose. Private and protected files are never read.";
    expect(app).toContain(`hint: "${offered}"`);
    expect(app).toContain(`return "${offered}";`);
    expect(nav).toContain(`help: "${offered}"`);
    expect(tutorials).toContain("Projects › Search inside files searches the text of the project docs in the projects you choose.");
  });

  it("opens on All projects when no current project exists", () => {
    expect(scopeForDocumentSearchEntry("current", null)).toBe("all");
    expect(scopeForDocumentSearchEntry("current", 7)).toBe("current");
    expect(scopeForDocumentSearchEntry("all", null)).toBe("all");
  });

  it("keeps every project-scoped Discover tool usable when no project is selected", () => {
    expect(scopeForDiscoveryEntry("current", null)).toBe("all");
    expect(scopeForDiscoveryEntry("current", 7)).toBe("current");
    expect(scopeForDiscoveryEntry("all", null)).toBe("all");
    expect(scopeForDiscoveryEntry("file", null)).toBe("file");
  });

  it("uses the indexed path as the distinguishing result label", () => {
    expect(documentHitPathLabel({ path: "data/README.md" })).toBe("data/README.md");
    expect(documentHitPathLabel({ path: "\\\\?\\C:\\Work\\Project\\README.md" })).toBe("C:\\Work\\Project\\README.md");
    expect(documentHitPathLabel({ title: "README.md", path: "README.md" }, "Sample3DProject")).toBe("Sample3DProject / Top of the project");
  });

  it("hides snippets that only repeat the title or path", () => {
    expect(documentHitSnippet({ title: "README.md", path: "README.md", snippet: "README.md" })).toBeNull();
    expect(documentHitSnippet({ title: "README.md", path: "docs/README.md", snippet: "docs/README.md" })).toBeNull();
    expect(documentHitSnippet({ title: "README.md", path: "docs/README.md", snippet: "Install steps and project notes" })).toBe("Install steps and project notes");
  });

  it("removes Markdown source markers from readable result snippets", () => {
    expect(documentHitSnippet({
      title: "PACKAGING.md",
      path: "docs/PACKAGING.md",
      snippet: "# Packaging & release\n\nShips as **two editions**."
    })).toBe("Packaging & release Ships as two editions.");
  });

  it("does not allow Current project search without a selected project", () => {
    expect(canRunDocumentSearch("current", null)).toBe(false);
    expect(canRunDocumentSearch("current", 7)).toBe(true);
    expect(canRunDocumentSearch("current", 7, [{ id: 7 }])).toBe(true);
    expect(canRunDocumentSearch("current", 7, [{ id: 1 }])).toBe(false);
    expect(canRunDocumentSearch("current", 7, [])).toBe(false);
    expect(canRunDocumentSearch("all", null)).toBe(true);
  });

  it("requires a useful query before submitting document search", () => {
    expect(canSubmitDocumentSearch("r", false, false)).toBe(false);
    expect(canSubmitDocumentSearch("README", true, false)).toBe(false);
    expect(canSubmitDocumentSearch("README", false, true)).toBe(false);
    expect(canSubmitDocumentSearch("README", false, false)).toBe(true);
  });

  it("blocks submission while a typed project name is ambiguous", () => {
    const resolution = resolveProjectPickerInput([
      { id: 1, name: "SampleGarden", path: "C:\\Work\\SampleGarden" },
      { id: 2, name: "SampleGarden Tools", path: "C:\\Work\\SampleGarden-Tools" }
    ], "sample");

    expect(resolution.kind).toBe("ambiguous");
    expect(canSubmitDocumentSearch("README", false, resolution.kind !== "resolved")).toBe(false);
  });

  it("labels current-project scopes with the selected project", () => {
    const projects = [
      { id: 1, name: "Sample3DProject" },
      { id: 7, name: "sample-story-project" }
    ];

    expect(currentProjectScopeLabel(projects, 7)).toBe("Current project: sample-story-project");
    expect(currentProjectScopeLabel(projects, null)).toBe("Current project (pick one in the sidebar)");
    expect(canRunCurrentProjectScope("current", null)).toBe(false);
    expect(canRunCurrentProjectScope("current", 7)).toBe(true);
    expect(canRunCurrentProjectScope("all", null)).toBe(true);
    expect(canRunCurrentProjectScope("file", null)).toBe(true);
  });

  it("offers Safe Manage only for the active project that the search actually targets", () => {
    const projects = [{ id: 1, name: "Alpha" }, { id: 2, name: "Beta" }];

    expect(documentSafeManageProject("current", 1, null, projects)?.id).toBe(1);
    expect(documentSafeManageProject("project", 1, 1, projects)?.id).toBe(1);
    expect(documentSafeManageProject("project", 1, 2, projects)).toBeNull();
    expect(documentSafeManageProject("all", 1, null, projects)).toBeNull();
    expect(documentSafeManageProject("current", 9, null, projects)).toBeNull();
  });
});

describe("Discover search criteria", () => {
  it("hides the saved-preset chooser until at least one preset exists", () => {
    expect(shouldShowLostPresetPicker([])).toBe(false);
    expect(shouldShowLostPresetPicker([{ name: "Old drafts" }])).toBe(true);
  });

  it("keeps exhaustive size presets in Advanced mode", () => {
    expect(searchMinPresetForMode("0", false, "100m")).toBe("100m");
    expect(searchMinPresetForMode("custom", false, "10m")).toBe("10m");
    expect(searchMinPresetForMode("0", true, "100m")).toBe("0");
    // Forgotten projects allow Any size in Simple view; a custom size stays Detailed-only.
    expect(searchMinPresetForMode("0", false, "100m", true)).toBe("0");
    expect(searchMinPresetForMode("custom", false, "100m", true)).toBe("100m");
  });

  it("keeps an all-project document search current when only the selected project changes", () => {
    const base = {
      query: " README ",
      scope: "all" as const,
      projectId: 1,
      indexedKind: "context",
      pathFilter: " Docs ",
      nameFilter: "",
      limit: 10,
      includeFixtureProjects: false
    };

    expect(documentSearchCriteriaKey(base)).toBe(documentSearchCriteriaKey({ ...base, projectId: 7 }));
    expect(documentSearchCriteriaKey(base)).not.toBe(documentSearchCriteriaKey({ ...base, limit: 0 }));
  });

  it("tracks the chosen project scope without making All projects stale", () => {
    const base = {
      query: "README",
      scope: "project" as const,
      projectId: 1,
      indexedKind: "context",
      pathFilter: "",
      nameFilter: "",
      limit: 10,
      includeFixtureProjects: false
    };

    expect(documentSearchCriteriaKey(base)).not.toBe(documentSearchCriteriaKey({ ...base, projectId: 7 }));
    expect(documentSearchCriteriaKey({ ...base, scope: "all" })).toBe(
      documentSearchCriteriaKey({ ...base, scope: "all", projectId: 7 })
    );
  });

  it("normalizes signal order but tracks the active orphan filters", () => {
    const base = {
      mode: "lost" as const,
      scope: "all" as const,
      projectId: null,
      minPreset: "100m",
      customMiB: 999,
      includePartial: false,
      stalePreset: "any",
      signals: ["no_context", "git_absent"],
      keyword: " Old ",
      assetKind: "all",
      minConfidence: "Low",
      includeFixtureProjects: false
    };

    expect(orphanSearchCriteriaKey(base)).toBe(orphanSearchCriteriaKey({
      ...base,
      customMiB: 123,
      signals: ["git_absent", "no_context"]
    }));
    expect(orphanSearchCriteriaKey(base)).not.toBe(orphanSearchCriteriaKey({ ...base, keyword: "archive" }));
  });

  it("tracks the file target only for file-scoped duplicate searches", () => {
    const base = {
      scope: "file" as const,
      projectId: 7,
      currentFileNodeId: 101,
      minPreset: "10m",
      customMiB: 10,
      fileKind: "all",
      limit: 25,
      includeFixtureProjects: false
    };

    expect(duplicateSearchCriteriaKey(base)).not.toBe(duplicateSearchCriteriaKey({ ...base, currentFileNodeId: 102 }));
    expect(duplicateSearchCriteriaKey({ ...base, scope: "all" })).toBe(duplicateSearchCriteriaKey({
      ...base,
      scope: "all",
      projectId: 99,
      currentFileNodeId: 999
    }));
  });
});

describe("Discover orphan candidate rows", () => {
  it("keeps same-name assets distinguishable by showing their path", () => {
    expect(orphanCandidatePathLabel("sample-story-project\\sample-animation_preview.mp4")).toBe("sample-story-project\\sample-animation_preview.mp4");
    expect(orphanCandidatePathLabel("models")).toBe("models");
    expect(orphanCandidatePathLabel(".")).toBe("The project folder itself");
  });

  it("separates ownership, signal and footprint from the candidate reason", () => {
    expect(orphanCandidateFacts({
      projectName: "sample-story-project",
      confidence: "Low",
      physicalBytes: 480.4 * 1024 * 1024,
      footprintPartial: true
    })).toEqual(["Project: sample-story-project", "How sure: Maybe", "480.4 MB+"]);

    // Files with no known links are a hint, so even High stops at Very likely.
    expect(orphanCandidateFacts({
      candidateKind: "folder",
      confidence: "High",
      physicalBytes: null,
      footprintPartial: false
    })).toEqual(["Folder", "How sure: Very likely", "Size not known yet"]);

    // A forgotten project with 3 or more reasons (High) can be Sure.
    expect(orphanCandidateFacts({
      candidateKind: "project",
      projectName: "SampleBella",
      confidence: "High",
      physicalBytes: null,
      footprintPartial: false
    }, "finding")).toEqual(["Project: SampleBella", "How sure: Sure", "Size not known yet"]);
    // An example project never shows its internal address as a folder.
    expect(orphanCandidatePathLabel("fixture://markdown-project")).toBe("Example project, not a real folder");
    expect(orphanCandidatePathLabel("fixture://markdown-project/docs/models")).toBe("docs/models");
  });

  it("distinguishes returned candidates from all matching candidates", () => {
    expect(orphanResultCountLabel({ candidates: [{}, {}], total: 81 }, false)).toBe("Showing 2 of 81");
    expect(orphanResultCountLabel({ candidates: [{}], total: 1 }, false)).toBe("1");
    expect(orphanResultCountLabel(null, true)).toBe("searching…");
    expect(orphanResultCountLabel(null, false)).toBe("not searched yet");
    // A short list never reads as complete: the projects the search couldn't look at are named.
    expect(orphanNotCheckedNotice(null)).toBeNull();
    expect(orphanNotCheckedNotice({})).toBeNull();
    expect(orphanNotCheckedNotice({ projectsNotChecked: 0 })).toBeNull();
    expect(orphanNotCheckedNotice({ projectsNotChecked: 1 })).toBe("1 project wasn't checked: its file links need working out again after a scan. A cleanup check on any project works them out once every scan has finished. Then run this search again.");
    expect(orphanNotCheckedNotice({ projectsNotChecked: 3 })).toBe("3 projects weren't checked: their file links need working out again after a scan. A cleanup check on any project works them out once every scan has finished. Then run this search again.");
  });

  it("keeps whole projects visible and groups nested folders by owner", () => {
    const candidate = (overrides: Partial<LostProjectCandidate>): LostProjectCandidate => ({
      projectId: 7,
      nodeId: 7,
      navId: null,
      candidateKind: "project",
      displayName: "SampleWorkstation",
      path: "C:\\Work\\Projects\\SampleWorkstation",
      confidence: "High",
      reason: "Passive project-review signal.",
      signals: ["no_recent_opens"],
      apparentBytes: 100,
      physicalBytes: 100,
      footprintPartial: false,
      ...overrides
    });
    const project = candidate({});
    const models = candidate({ nodeId: 70, navId: 700, candidateKind: "folder", displayName: "models", path: "models" });
    const outputs = candidate({ projectId: 9, nodeId: 90, navId: 900, candidateKind: "folder", displayName: "outputs", path: "outputs" });

    expect(groupLostCandidatesForDisplay([project, models, outputs], [
      { id: 7, name: "SampleWorkstation" },
      { id: 9, name: "SampleBella" }
    ])).toEqual({
      projectCandidates: [project],
      folderGroups: [
        { projectId: 7, projectName: "SampleWorkstation", candidates: [models] },
        { projectId: 9, projectName: "SampleBella", candidates: [outputs] }
      ]
    });
  });
});

function discoveryCandidate(overrides: Partial<ProjectDiscoveryCandidate> = {}): ProjectDiscoveryCandidate {
  return {
    path: "C:\\Work\\Alpha",
    displayName: "Alpha",
    projectKind: "code_project",
    confidence: "high",
    score: 90,
    sourceKinds: [],
    signals: [{ kind: "session_path", label: "AI session working directory", detail: null, confidence: "high" }],
    alreadyRegistered: false,
    existingProjectId: null,
    overlapKind: "none",
    nestedUnderRegistered: null,
    containsRegisteredRoots: [],
    estimatedFiles: 12,
    estimatedBytes: 2048,
    estimatePartial: false,
    ...overrides
  };
}

function discoveryReport(candidates: ProjectDiscoveryCandidate[]): ProjectDiscoveryReport {
  return {
    candidates,
    sessions: [],
    totalCandidates: candidates.length,
    totalSessions: 0,
    durationMs: 1200,
    searchedLocations: [{ sourceKind: "codex", sourceLabel: "Codex", path: "C:\\Synthetic", exists: true }]
  };
}

describe("Find projects results", () => {
  const added = discoveryCandidate({ path: "C:\\Work\\Added", displayName: "Added one", alreadyRegistered: true, existingProjectId: 42 });
  const addable = discoveryCandidate();
  const alreadyThere = discoveryCandidate({ path: "C:\\Work\\Old", displayName: "Old", alreadyRegistered: true, existingProjectId: 7 });
  const nested = discoveryCandidate({ path: "C:\\Work\\Old\\child", displayName: "child", overlapKind: "inside_registered_root", nestedUnderRegistered: "C:\\Work\\Old" });
  const tool = discoveryCandidate({ path: "C:\\Users\\me\\.codex", displayName: ".codex" });
  const noConversation = discoveryCandidate({ path: "C:\\Work\\Quiet", displayName: "Quiet", signals: [] });
  const report = discoveryReport([added, addable, alreadyThere, nested, tool, noConversation]);
  const render = (props: Record<string, unknown> = {}) => renderToStaticMarkup(createElement(DiscoverProjectDiscoveryView, {
    loading: false,
    error: null,
    report,
    runProjectDiscovery: () => undefined,
    addCandidateAsRoot: () => undefined,
    addVisibleCandidatesAsRoots: () => undefined,
    onOpenSession: () => undefined,
    ...props
  }));

  it("keeps a folder added since Code Hangar opened visible with a way to open it", () => {
    const html = render({ recentlyAddedPaths: new Set([added.path]), onOpenProject: () => undefined });
    expect(html).toContain("Added one");
    expect(html).toContain("Added · Open");
    expect(html).toContain("Add to Code Hangar");
    expect(html).toContain("1 new project to review");
    // A project already in Code Hangar before this session is still hidden.
    expect(html).not.toContain(">Old<");
    const hidden = render();
    expect(hidden).not.toContain("Added one");
  });

  it("reopens a filtered conversation list with its groups still collapsed or expanded", () => {
    const session = {
      path: "fixture://first", displayName: "Review one", sourceKind: "codex_sessions", sourceLabel: "ChatGPT",
      sessionKind: "ChatGPT", confidence: "High", linkedProjectPaths: [], linkedRegisteredProjectIds: [], association: "loose_session"
    };
    const sessions = [session, { ...session, displayName: "Unrelated" }, { ...session, sessionKind: "Claude", displayName: "Review two" }];
    const html = render({
      report: { ...report, sessions, totalSessions: sessions.length },
      conversationListRef: { current: { query: "Review", collapsedGroups: { Claude: true } } }
    });
    expect(html).toContain('value="Review"');
    expect(html).toContain("Review one");
    expect(html).not.toContain("Review two");
    expect(html).not.toContain("Unrelated");
    expect(html).toContain('aria-expanded="false"');
  });

  it("says why suggestions are hidden instead of implying nothing else was found", () => {
    const visible = [addable];
    expect(hiddenDiscoveryCandidateSummary(report.candidates, visible)).toBe(
      "Not shown: 2 already in Code Hangar, 1 inside, or containing, a project folder you added, 1 tool or system folder, 1 folder with no AI conversation."
    );
    expect(hiddenDiscoveryCandidateSummary([addable], [addable])).toBeNull();
    expect(render()).toContain("Not seeing a project?");
    expect(render()).toContain("Include tool and system folders");
  });

  it("shows a folder search's result at the top with the next searches", () => {
    const folderReport: ProjectDiscoveryReport = {
      ...report,
      searchedLocations: [{ sourceKind: "deep_scan_root", sourceLabel: "Folder you searched", path: "D:\\Work", exists: true }, ...report.searchedLocations]
    };
    const html = render({ report: folderReport, folderSearch: { folder: "D:\\Work", addedCount: 3 }, onSearchFolder: () => undefined });
    expect(html).toContain("Results for D:\\Work");
    expect(html).toContain("3 added for you");
    expect(html).toContain("1 suggestion to review");
    expect(html).toContain("Search another folder…");
    expect(html).toContain("Search the whole PC");
    expect(render()).not.toContain("Results for");
  });

  it("drops the folder-search banner once a whole-PC or conversations report replaces the list", () => {
    // Search the whole PC, Find projects, Include tool and system folders and
    // the conversation refreshes all replace the report without clearing the
    // folder search; the banner must not describe a list it didn't produce.
    const html = render({ folderSearch: { folder: "D:\\Work", addedCount: 3 }, onSearchFolder: () => undefined });
    expect(html).not.toContain("Results for");
    expect(html).not.toContain("Only folders inside it are listed");
  });

  it("doesn't repeat a row's Added state as registration chips", () => {
    const addedWithState = discoveryCandidate({
      path: "C:\\Work\\Added",
      displayName: "Added one",
      alreadyRegistered: true,
      existingProjectId: 42,
      overlapKind: "already_registered",
      signals: [
        { kind: "session_path", label: "AI session working directory", detail: null, confidence: "high" },
        { kind: "already_registered", label: "Added to Code Hangar", detail: null, confidence: "High" },
        { kind: "already_registered", label: "Already registered in Code Hangar", detail: null, confidence: "High" },
        { kind: "registered_project_id", label: "Code Hangar project id", detail: "42", confidence: "High" },
        { kind: "nested_registered_root", label: "Inside a project folder you already added", detail: "C:\\Work", confidence: "High" },
        { kind: "contains_registered_root", label: "Contains a project folder you already added", detail: "C:\\Work\\Added\\child", confidence: "High" }
      ]
    });
    const html = render({ report: discoveryReport([addedWithState, addable]), recentlyAddedPaths: new Set([addedWithState.path]), onOpenProject: () => undefined });
    expect(html).toContain("Added · Open");
    expect(html).toContain("An AI conversation worked in this folder.");
    // Class names aside, nothing on the page says "registered" or shows an id.
    expect(html.replace(/class="[^"]*"/g, "")).not.toMatch(/registered/i);
    expect(html).not.toContain("project id");
    expect(html).not.toContain("Added to Code Hangar");
    expect(html).not.toContain("a project folder you already added");
    expect(projectCandidateSignalChips(addedWithState.signals).visible.map((chip) => chip.label)).toEqual(["AI conversations"]);
  });

  it("counts the end-of-search summary the same way the page lists suggestions", () => {
    expect(discoverySummaryCounts(report, new Set([added.path]))).toEqual({
      foundInTotal: 6,
      alreadyInCodeHangar: 1,
      toReview: 1
    });
    // Nothing added: an addable folder with an AI conversation still waits for review.
    expect(discoverySummaryCounts(discoveryReport([addable]))).toEqual({ foundInTotal: 1, alreadyInCodeHangar: 0, toReview: 1 });
  });

  it("keeps every card where it was after Add to Code Hangar, so the next click hits the card aimed at", () => {
    // If the list reorders after one card is added, the next click adds "md"
    // instead of "m3".
    const card = (name: string, alreadyRegistered = false) =>
      discoveryCandidate({ path: `C:\\Projects\\${name}`, displayName: name, alreadyRegistered });
    const arrived = [card("m1"), card("m3"), card("md")];
    const first = stableDiscoveryOrder(arrived, null);
    expect(first).toEqual(["C:\\Projects\\m1", "C:\\Projects\\m3", "C:\\Projects\\md"]);

    // After adding m1, the report marks it added in place.
    const afterAdd = [card("m1", true), card("m3"), card("md")];
    const second = stableDiscoveryOrder(afterAdd, first);
    expect(second).toEqual(first);
    expect(second.indexOf("C:\\Projects\\m3")).toBe(1);

    // Rendered: the added card stays first, marked Added, and m3 is still second.
    const html = renderToStaticMarkup(createElement(DiscoverProjectDiscoveryView, {
      loading: false,
      error: null,
      report: discoveryReport(afterAdd),
      recentlyAddedPaths: new Set(["C:\\Projects\\m1"]),
      runProjectDiscovery: () => undefined,
      addCandidateAsRoot: () => undefined,
      addVisibleCandidatesAsRoots: () => undefined,
      onOpenSession: () => undefined
    }));
    // A fresh view with no earlier order still lists waiting suggestions first.
    expect(html.indexOf("Add to Code Hangar: m3")).toBeLessThan(html.indexOf("Add to Code Hangar: md"));

    // A new set of results, or a search still running, gets a fresh order.
    const newResults = [card("m1", true), card("m3"), card("x")];
    expect(stableDiscoveryOrder(newResults, second)).toEqual(["C:\\Projects\\m3", "C:\\Projects\\x", "C:\\Projects\\m1"]);
    expect(stableDiscoveryOrder(afterAdd, first, true)).toEqual(["C:\\Projects\\m3", "C:\\Projects\\md", "C:\\Projects\\m1"]);
  });

  it("shows which place a folder search is checking, in every edition", () => {
    const discoverSource = readFileSync(new URL("../views/DiscoverView.tsx", import.meta.url), "utf8") as string;
    const progress = discoverSource.slice(discoverSource.indexOf("export function DiscoveryProgress"));
    expect(progress).toContain("api.projectDiscoveryStep()");
    expect(progress).toContain("step ? `${step}… ${seconds}s`");
    const mainRs = readFileSync(new URL("../../src-tauri/src/main.rs", import.meta.url), "utf8") as string;
    // Registered in each of the three command lists, next to the search itself.
    expect(mainRs.match(/project_discovery_deep_scan,\s+project_discovery_step,/g)).toHaveLength(3);
  });
});

describe("Folder-search suggestions say what they found", () => {
  // A folder with no AI data: only its own files made it a suggestion.
  const quiet = discoveryCandidate({
    path: "D:\\Work\\Quiet",
    displayName: "Quiet",
    confidence: "High",
    signals: [
      { kind: "folder_markers", label: "Project files found in this folder", detail: null, confidence: "High" },
      { kind: "agent_context", label: "AGENTS.md agent context", detail: "AGENTS.md", confidence: "High" },
      { kind: "gemini_context", label: "Gemini/Antigravity context", detail: "GEMINI.md", confidence: "Medium" },
      { kind: "readme", label: "README project context", detail: "README.md", confidence: "Medium" },
      { kind: "node_project", label: "Node project manifest", detail: "package.json", confidence: "Medium" },
      { kind: "git_metadata", label: "Local .git metadata", detail: null, confidence: "High" }
    ],
    estimatedFiles: 8,
    estimatedBytes: 280,
    estimatePartial: false
  });
  const renderReport = (report: ProjectDiscoveryReport, props: Record<string, unknown> = {}) => renderToStaticMarkup(createElement(DiscoverProjectDiscoveryView, {
    loading: false,
    error: null,
    report,
    runProjectDiscovery: () => undefined,
    addCandidateAsRoot: () => undefined,
    addVisibleCandidatesAsRoots: () => undefined,
    onOpenSession: () => undefined,
    ...props
  }));

  it("names the real reasons a suggestion was found, never an AI app link it didn't find", () => {
    expect(candidateFoundFromText(quiet)).toBe("From the folder's files only");
    expect(candidateFoundFromText(quiet)).not.toContain("AI apps");
    expect(candidateFoundFromText(quiet, true)).toBe("From your AI apps and the folder's files");
    expect(candidateFoundFromText(discoveryCandidate())).toBe("From your AI apps");
    expect(candidateFoundFromText(discoveryCandidate({ signals: [{ kind: "app_project_registry", label: "Deliberately opened in a local AI app", detail: null, confidence: "High" }] }))).toBe("From your AI apps");
    // Row-state signals (already added, inside an added folder) are not reasons.
    expect(candidateFoundFromText(discoveryCandidate({ signals: [{ kind: "already_registered", label: "Already registered in Code Hangar", detail: null, confidence: "High" }] }))).toBe("Found during the search");
  });

  it("shows project-doc files by name, never with the word context", () => {
    const chips = projectCandidateSignalChips(quiet.signals);
    const labels = chips.visible.map((chip) => chip.label);
    expect(labels).toEqual(["Project files found in this folder", "AGENTS.md", "GEMINI.md", "README", "package.json", "Git"]);
    for (const chip of chips.visible) {
      expect(`${chip.label} ${chip.help}`).not.toMatch(/context|manifest|metadata/i);
    }
    expect(chips.visible[1].help).toContain("It has an AGENTS.md file");
    expect(chips.visible[4].help).toContain("It has a package.json file");
    expect(chips.visible[5].help).toContain("It uses Git.");
  });

  it("says what the quick count counts instead of passing it off as the folder total", () => {
    expect(candidateQuickCountLabel(quiet)).toBe("Quick count: 8 files and folders, 280 B, not counting build or package folders");
    expect(candidateQuickCountLabel({ estimatedFiles: 2000, estimatedBytes: 1024, estimatePartial: true })).toBe("Quick count: 2,000+ files and folders, 1.00 KB+, not counting build or package folders");
    expect(candidateQuickCountLabel({ estimatedFiles: 1, estimatedBytes: 10, estimatePartial: false })).toContain("1 file or folder,");
    expect(candidateQuickCountLabel({ estimatedFiles: null, estimatedBytes: null, estimatePartial: false })).toBe("Quick count: not known yet");
    // An unknown size is never shown as 0.
    expect(candidateQuickCountLabel({ estimatedFiles: 3, estimatedBytes: null, estimatePartial: false })).toContain("Size not known yet");

    const html = renderReport(discoveryReport([discoveryCandidate()]));
    expect(html).toContain("How sure: Sure · From your AI apps</small>");
    expect(html).toContain('data-help="How sure: Sure. From your AI apps."');
    expect(html).toContain("Quick count: 12 files and folders, 2.00 KB, not counting build or package folders");
    expect(html).toContain("It isn&#x27;t the folder&#x27;s full size.");
    expect(html).not.toContain("and what&#x27;s in the folder");
    expect(html).not.toMatch(/· 12 files ·/);
  });

  it("offers a folder search's only project directly when it's hidden for having no AI conversation", () => {
    const folderReport: ProjectDiscoveryReport = {
      ...discoveryReport([quiet]),
      searchedLocations: [{ sourceKind: "deep_scan_root", sourceLabel: "Folder you searched", path: "D:\\Work", exists: true }]
    };
    const html = renderReport(folderReport, { folderSearch: { folder: "D:\\Work", addedCount: 0 }, onSearchFolder: () => undefined });
    expect(html).toContain("1 project found, hidden because it has no AI conversation yet.");
    expect(html).toContain("You searched this folder, so you can show it and add what you want.");
    expect(html).toContain("Show 1 hidden project");
    expect(html).toContain("Search another folder…");
    expect(html).not.toContain("No new projects to review.");
    // Showing it adds nothing by itself.
    expect(html).toContain("Nothing is added until you choose.");

    // Outside a folder search the same offer stays, worded for a whole-PC list.
    const wide = renderReport(discoveryReport([quiet]), { onSearchFolder: () => undefined });
    expect(wide).toContain("Show 1 hidden project");
    expect(wide).toContain("Search a folder or drive…");
    expect(wide).not.toContain("You searched this folder");

    // Nothing hidden for that reason: the plain empty state is unchanged.
    const none = renderReport(discoveryReport([discoveryCandidate({ alreadyRegistered: true, existingProjectId: 3 })]));
    expect(none).toContain("No new projects to review.");
    expect(none).not.toContain("hidden project");

    expect(hiddenNoConversationTitle(3)).toBe("3 projects found, hidden because they have no AI conversation yet.");
    expect(hiddenNoConversationDetail(3, true)).toContain("show them");
    expect(showHiddenNoConversationLabel(3)).toBe("Show 3 hidden projects");
  });

  it("offers the hidden projects when the only rows in view are ones already added", () => {
    // A second search of the same folder can find one new project and hide it behind "Added"
    // rows. It must not say everything is already added without a way to show it.
    const source = readFileSync(new URL("../views/DiscoverView.tsx", import.meta.url), "utf8") as string;
    expect(source).toContain("{addableCandidates.length === 0 && hiddenLowConfidenceCount > 0 && !showLowerConfidence ? (");
    expect(source).not.toContain("{visibleCandidates.length === 0 && hiddenLowConfidenceCount > 0 && !showLowerConfidence ? (");
    expect(source).toContain("addedCount > 0 && !(hiddenLowConfidenceCount > 0 && !showLowerConfidence) ? (");
  });

  it("lets Show hidden projects work while a search runs, like its checkbox", () => {
    // A new search keeps the last list on screen until it ends. The button was
    // disabled all that time, so a click during a search (Find projects, or Find
    // AI conversations in the sidebar) did nothing and a second click was needed.
    const html = renderReport(discoveryReport([quiet]), { loading: true, onSearchFolder: () => undefined });
    const button = /<button[^>]*>Show 1 hidden project<\/button>/.exec(html)?.[0];
    expect(button).toBeDefined();
    expect(button).not.toContain("disabled");
    // Starting another search still waits for the one running.
    expect(/<button[^>]*>Search a folder or drive…<\/button>/.exec(html)?.[0]).toContain('disabled=""');
    // The checkbox that does the same was never disabled.
    const checkbox = /<input type="checkbox"[^>]*\/>Include folders with no AI conversation/.exec(html)?.[0];
    expect(checkbox).toBeDefined();
    expect(checkbox).not.toContain("disabled");
  });

  it("keeps the search progress row's place when no search runs, so nothing below it moves", () => {
    // The row used to appear only during a search. When a search ended, everything under it
    // moved up by the row's height, and a click aimed at Show hidden projects landed on the
    // line below it.
    const idle = renderReport(discoveryReport([quiet]), { loading: false });
    const running = renderReport(discoveryReport([quiet]), { loading: true });
    const rowBetweenButtonsAndResults = (html: string) => {
      const panel = html.slice(html.indexOf('class="discovery-run-actions"'), html.indexOf('class="discovery-summary-grid"'));
      return panel.match(/<div class="discovery-progress(?: [^"]*)?"[^>]*>/g) ?? [];
    };
    expect(rowBetweenButtonsAndResults(running)).toEqual([expect.stringContaining('class="discovery-progress" role="status"')]);
    expect(rowBetweenButtonsAndResults(idle)).toEqual(['<div class="discovery-progress discovery-progress-space" aria-hidden="true">']);
    // The same row, built the same way: a track and one line of text, so it has the same height.
    expect(running).toContain('<div class="discovery-progress-track" aria-hidden="true"><span></span></div><span class="discovery-progress-copy" title="Looking for projects and AI conversations… 0s">Looking for projects and AI conversations… 0s</span>');
    expect(idle).toContain('<div class="discovery-progress discovery-progress-space" aria-hidden="true"><div class="discovery-progress-track"></div><span class="discovery-progress-copy"> </span></div>');
    expect(idle).not.toContain('role="status" aria-live="polite" data-help="Looking through');
    // It's hidden, never removed: the space it takes stays the same.
    const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
    expect(styles).toContain(".app-shell .discovery-progress-space {\n  visibility: hidden;\n}");
    expect(styles.match(/discovery-progress-space/g)).toHaveLength(1);
  });

  it("keeps a long search step on one line, so the row never grows past the space it keeps", () => {
    // A step names the place being checked and can be long. Wrapped onto a second line,
    // it made the running row taller than the empty one, and everything below moved.
    const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
    const rule = /\.discovery-progress-copy \{([^}]*)\}/.exec(styles)?.[1] ?? "";
    for (const declaration of ["white-space: nowrap;", "overflow: hidden;", "text-overflow: ellipsis;", "min-width: 0;", "flex: 0 1 auto;"]) {
      expect(rule).toContain(declaration);
    }
    expect(styles.match(/\.discovery-progress-copy\b/g)).toHaveLength(1);
    // The row sits in the panel's grid column. Without this, a one-line copy made that
    // column (and every row in it) wider than the panel instead of being cut short.
    expect(/\.discovery-progress \{([^}]*)\}/.exec(styles)?.[1]).toContain("min-width: 0;");
    // What "…" cuts off stays readable: the whole line is its title.
    const view = readFileSync(new URL("../views/DiscoverView.tsx", import.meta.url), "utf8") as string;
    expect(view).toContain('<span className="discovery-progress-copy" title={copy}>{copy}</span>');
  });
});

describe("Discover plain wording helpers", () => {
  it("uses the fixed confidence scale and never calls a result safe", () => {
    expect(confidenceWord("High")).toBe("Sure");
    expect(confidenceWord("medium")).toBe("Very likely");
    expect(confidenceWord("Low")).toBe("Maybe");
    expect(confidenceWord(null)).toBe("Can't tell");
    // A value outside the scale is never shown raw.
    expect(confidenceWord("bogus")).toBe("Can't tell");
    // Hints (files with no known links, possible duplicates) never read Sure.
    expect(confidenceWord("High", "hint")).toBe("Very likely");
    expect(confidenceWord("Low", "hint")).toBe("Maybe");
  });

  it("uses the same scale as the rest of the app, so the two can't drift", () => {
    for (const value of ["High", "strong", "Medium", "possible", "Low", "weak", "unclear", null]) {
      expect(confidenceWord(value).toLowerCase()).toBe(plainConfidenceLabel(value, "link").replace(/^Link: /, "").toLowerCase());
      expect(confidenceWord(value, "hint").toLowerCase()).toBe(plainConfidenceLabel(value, "local signal").replace(/^How sure: /, "").toLowerCase());
    }
  });

  it("rates each Find projects list with the right subject: hints are never Sure, forgotten projects can be", () => {
    const discoverSource = readFileSync(new URL("../views/DiscoverView.tsx", import.meta.url), "utf8") as string;
    // DiscoverView keeps no scale of its own; the one in ui.tsx is re-exported.
    expect(discoverSource).not.toContain("CONFIDENCE_SCALE");
    expect(discoverSource).toContain("export { confidenceWord };");
    // Files with no known links: the default subject is "hint".
    expect(discoverSource).toContain("}, confidenceSubject: ConfidenceSubject = \"hint\") {");
    expect(discoverSource).toContain("{orphanCandidateFacts(candidate).map(");
    // Forgotten projects: a finding, so 3 or more reasons that suggest the
    // project was left alone read Sure (see lostCandidateConfidence).
    expect(discoverSource).toContain("{orphanCandidateFacts({ ...candidate, projectName, confidence: lostCandidateConfidence(candidate) }, \"finding\").slice(candidate.candidateKind === \"project\" ? 1 : 0).map(");
    // Possible duplicates: a hint until Compare every byte has run.
    expect(discoverSource).toContain("How sure: {confidenceWord(group.confidence, \"hint\")}");

    const group = { ...duplicateGroup(4, ["models/a.gguf", "models/b.gguf"]), confidence: "High" };
    const html = renderToStaticMarkup(createElement(DiscoverDuplicatesView, {
      duplicateScope: "all",
      setDuplicateScope: () => undefined,
      preview: null,
      duplicateMinPreset: "10m",
      setDuplicateMinPreset: () => undefined,
      duplicateCustomMiB: 10,
      setDuplicateCustomMiB: () => undefined,
      duplicateFileKind: "all",
      setDuplicateFileKind: () => undefined,
      duplicateLimit: 25,
      setDuplicateLimit: () => undefined,
      duplicateLoading: false,
      duplicateSearchError: null,
      loadDuplicateCandidates: () => undefined,
      duplicateHasRun: true,
      duplicateCandidates: { groups: [group], total: 1 },
      advancedMode: false,
      openNode: () => undefined,
      showFileMenu: () => undefined,
      projects: [],
      selectedProjectId: null,
      confirmState: {},
      setConfirmState: () => undefined
    }));
    expect(html).toContain("How sure: Very likely");
    expect(html).not.toContain("How sure: Sure");
  });

  it("starts Forgotten projects at Any size and keeps Files with no known links at its own size filter", () => {
    const appSource = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
    expect(appSource).toContain("const [lostMinPreset, setLostMinPreset] = useState(\"0\");");
    expect(appSource).toContain("const [assetMinPreset, setAssetMinPreset] = useState(\"100m\");");
    expect(appSource).toContain("const orphanMinPreset = orphanMode === \"lost\" ? lostMinPreset : assetMinPreset;");
    // A saved Forgotten projects filter stores and restores the Forgotten projects size.
    expect(appSource).toContain("      minPreset: lostMinPreset,\n      customMiB: lostCustomMiB,");
    expect(appSource).toContain("    setLostMinPreset(preset.minPreset);\n    setLostCustomMiB(preset.customMiB);");
    // Simple view keeps Any size for Forgotten projects only.
    expect(searchMinPresetForMode("0", false, "100m", true)).toBe("0");
    expect(searchMinPresetForMode("0", false, "100m", false)).toBe("100m");
  });

  it("rates a forgotten project Sure only on 3 reasons that suggest it was left alone", () => {
    const facts = (signals: string[], confidence: string) => orphanCandidateFacts({
      candidateKind: "project",
      projectName: "SampleBella",
      confidence: lostCandidateConfidence({ signals, confidence }),
      physicalBytes: null,
      footprintPartial: false
    }, "finding");

    // The backend says High (3 signals), but two of them are "matches your
    // word" and "not fully scanned", which say nothing about being left alone.
    const padded = facts(["no_recent_opens", "keyword_match", "partial_inventory"], "High");
    expect(padded).toContain("How sure: Maybe");
    expect(padded).not.toContain("How sure: Sure");
    expect(facts(["no_recent_opens", "no_context", "keyword_match"], "High")).toContain("How sure: Very likely");
    expect(facts(["keyword_match", "partial_inventory"], "Medium")).toContain("How sure: Can't tell");
    expect(facts(["no_recent_opens", "no_context", "git_absent"], "High")).toContain("How sure: Sure");
    // Never higher than the backend rates it.
    expect(lostCandidateConfidence({ signals: ["no_recent_opens", "no_context", "git_absent"], confidence: "Low" })).toBe("Low");
    expect(lostCandidateConfidence({ signals: ["no_recent_opens"], confidence: "bogus" })).toBe("");
  });

  it("shows forgotten-project reasons as plain chips from the backend signal ids", () => {
    expect(lostCandidateReasons(["no_recent_opens", "no_context", "git_absent", "name_markers"])).toEqual([
      "Not opened in Code Hangar",
      "No project docs",
      "Not in Git",
      "Named old, draft or test"
    ]);
    expect(lostCandidateReasons(["future_signal"])).toEqual(["future signal"]);
  });

  it("explains a file with no known links without calling it unused", () => {
    expect(orphanAssetReason("Low")).toBe("No known links");
    // The backend's Medium rule matches these words in the path; they are quoted
    // as words in the name, never a label Code Hangar puts on the file.
    expect(orphanAssetReason("Medium")).toBe("No known links · its name or folder contains \"unused\" or \"orphan\"");
    expect(orphanAssetReason("Medium")).not.toMatch(/says unused or orphan/);
  });
});

describe("Project docs and Japanese, Chinese or Korean words", () => {
  it("says the limit where the person meets it, and only for those words in Project docs", async () => {
    const { CJK_DOCS_NOTE, hasCjkText } = await import("../views/DiscoverView");
    expect(hasCjkText("設定ファイル")).toBe(true);
    expect(hasCjkText("한국어")).toBe(true);
    expect(hasCjkText("fêté setup")).toBe(false);
    expect(CJK_DOCS_NOTE).toContain("Everything, databases included");
    expect(CJK_DOCS_NOTE).not.toContain("—");
    const view = readFileSync(new URL("../views/DiscoverView.tsx", import.meta.url), "utf8") as string;
    expect(view).toContain('{searchLevel === "docs" && hasCjkText(documentQuery) ? <span>{CJK_DOCS_NOTE}</span> : null}');
  });
});
