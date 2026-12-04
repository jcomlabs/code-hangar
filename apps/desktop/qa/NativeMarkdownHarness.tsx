import { useMemo, useRef, useState, type ComponentProps, type MouseEvent } from "react";
import { ProjectCenterView } from "../src/views/ProjectCenterView";
import { qaCasePath, qaNodeId, qaPreview, qaProject, qaTree, isQaSameDocumentFragment, type NativeMarkdownArtifact } from "./nativeMarkdownModel";

type ReaderProps = ComponentProps<typeof ProjectCenterView>;

export function NativeMarkdownHarness({ artifact }: { artifact: NativeMarkdownArtifact }) {
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [mode, setMode] = useState<"source" | "rendered">("rendered");
  const [openIds, setOpenIds] = useState([qaNodeId(0)]);
  const [theme, setTheme] = useState<"light" | "oled">("light");
  const [fontSize, setFontSize] = useState("comfortable");
  const [contrast, setContrast] = useState("standard");
  const [density, setDensity] = useState("comfortable");
  const [status, setStatus] = useState("QA ready. Choose a synthetic document; the native HTML is supplied unchanged to the real reader.");
  const [help, setHelp] = useState<string | null>(null);
  const suppressNextTabClickRef = useRef(false);
  const sample = artifact.cases[selectedIndex];
  const preview = useMemo(() => qaPreview(sample, selectedIndex, mode), [sample, selectedIndex, mode]);
  const project = useMemo(() => qaProject(artifact), [artifact]);
  const tree = useMemo(() => qaTree(artifact), [artifact]);
  const tabs = artifact.cases.flatMap((entry, index) => openIds.includes(qaNodeId(index)) ? [{ nodeId: qaNodeId(index), projectId: project.id, path: qaCasePath(entry), label: `${entry.id}.md` }] : []);

  const unavailable = () => setStatus("QA only: this action is inactive. This page tests the reader, not catalog, edition, IPC or disk operations.");
  const openNode = (nodeId: number) => {
    const index = artifact.cases.findIndex((_, offset) => qaNodeId(offset) === nodeId);
    if (index < 0) { setStatus("That document is not supplied by this synthetic corpus."); return; }
    setSelectedIndex(index);
    setOpenIds((current) => current.includes(nodeId) ? current : [...current, nodeId]);
    setStatus(`Native HTML case: ${artifact.cases[index].id}. Source and preview state are synthetic QA inputs, not disk reads.`);
  };
  const inertContext = (_item: unknown, event: MouseEvent<HTMLElement>) => { event.preventDefault(); unavailable(); };

  const readerProps: ReaderProps = {
    projectView: "files", setProjectView: (view) => { if (view !== "files") unavailable(); },
    selectedProject: project, selectedProjectId: project.id, preview, folderExplanation: null, previewMode: mode,
    setPreviewMode: (next) => { if (next === "source" || next === "rendered") setMode(next); else unavailable(); },
    editor: { available: false, draft: null, saving: false, dirty: false, canUndo: false, onChange: unavailable, onSave: async () => { unavailable(); return false; }, onRevert: unavailable, onUndo: unavailable },
    togglePin: unavailable, selectedPinned: false, tabs, draggedTabNodeId: null, tabDropTargetNodeId: null, showTabMenu: inertContext,
    suppressNextTabClickRef, openNode, openNodeInTree: openNode, startTabPointerDrag: unavailable,
    closeTab: (nodeId) => {
      if (openIds.length === 1) { setStatus("Keep one corpus document open in this reader-only QA page."); return; }
      const next = openIds.filter((id) => id !== nodeId);
      setOpenIds(next);
      if (preview.nodeId === nodeId) setSelectedIndex(artifact.cases.findIndex((_, index) => qaNodeId(index) === next.at(-1)));
    },
    loadStatus: "ready", loadError: null, loadProjectData: unavailable, contentGridStyle: { "--tree-pane-width": "300px" } as ReaderProps["contentGridStyle"],
    rootTreeItems: tree, expandedTree: new Set(), treePages: { root: { items: tree, total: tree.length, hasMore: false } }, treeLoading: new Set(),
    toggleExpandedTree: unavailable, loadTreeChildren: () => undefined, continueSubtreeScan: unavailable, explainFolder: unavailable,
    showTreeMenu: inertContext, showFileMenu: inertContext, showSessionMenu: inertContext, zoneShowProtectedMetadata: false, startTreeResize: unavailable,
    contextFiles: [], projectOverlapWarning: null, selectedFootprint: null, projectScanState: () => "scanned", projectStateLabel: () => "Synthetic display scaffold — no scan performed",
    canRescanProject: false, onRescanProject: unavailable, onOpenScanFolders: unavailable, projectSessions: [], onOpenSession: unavailable, onFindSessions: unavailable,
    relationships: null, relationshipsMembership: null, relationshipsLoading: false, graphMap: null, graphMapLoading: false, graphMapError: null,
    graphMapExpansion: { status: "idle", loadedItems: 0, totalItems: 0 }, onExpandGraphMap: unavailable, onPauseGraphMap: unavailable, onContinueGraphMap: unavailable,
    revealPreview: unavailable, zoneAllowSensitiveReveal: false, openProtectedSettings: unavailable, setStatusText: setStatus,
    onFileMutated: unavailable, changesUnlocked: false, onRequestChangeAccess: unavailable, onRelockChanges: unavailable,
    onOverview: unavailable, onAddProjects: unavailable, connectorBuild: false,
    // The reader-only QA page starts no program, so the shortcut is simply not offered here.
    cliShortcutAvailable: false, cliShortcut: null, cliShortcutBusy: false,
    onChooseCliTool: unavailable, onOpenProjectCli: unavailable
  };

  return <div className="app-shell qa-native-shell" data-theme={theme} data-font-size={fontSize} data-contrast={contrast} data-density={density}>
    <header className="qa-provenance">
      <div><strong>QA ONLY · Native renderer output · {artifact.cases.length} synthetic documents</strong>
        <p>No IPC, disk access, installation or native-app acceptance. Readiness and limits are UI scaffolding. Edition/catalog actions are inactive; only same-document fragment navigation is under test.</p>
        <small>Native execution: {artifact.provenance.nativeExecution} · {artifact.provenance.assertionCount} assertions · generated {artifact.provenance.generatedAt} · Git {artifact.provenance.gitCommit.slice(0, 12)}{artifact.provenance.workingTreeDirty ? " (working tree changes included)" : ""}</small>
      </div>
      <div className="qa-controls">
        <label>Corpus document<select aria-label="Native corpus document" value={sample.id} onChange={(event) => { const index = artifact.cases.findIndex((entry) => entry.id === event.target.value); if (index >= 0) openNode(qaNodeId(index)); }}>
          {artifact.cases.map((entry) => <option key={entry.id} value={entry.id}>{entry.id}</option>)}
        </select></label>
        <label>Theme<select value={theme} onChange={(event) => setTheme(event.target.value === "oled" ? "oled" : "light")}><option value="light">Light</option><option value="oled">OLED</option></select></label>
        <label>Text size<select value={fontSize} onChange={(event) => setFontSize(event.target.value)}><option value="compact">Compact</option><option value="comfortable">Comfortable</option><option value="large">Large</option><option value="xlarge">Extra large</option></select></label>
        <label>Contrast<select value={contrast} onChange={(event) => setContrast(event.target.value)}><option value="standard">Standard</option><option value="high">High</option></select></label>
        <label>Density<select value={density} onChange={(event) => setDensity(event.target.value)}><option value="compact">Compact</option><option value="comfortable">Comfortable</option><option value="spacious">Spacious</option></select></label>
      </div>
      <details className="qa-artifact-details"><summary>Artifact provenance and current native assertions</summary>
        <p>{artifact.provenance.boundary}</p>
        <p>Current source SHA-256: <code>{sample.sourceSha256}</code></p>
        <ul>{sample.assertions.map((assertion, index) => <li key={`${index}:${assertion}`}>{assertion}</li>)}</ul>
        <pre>{JSON.stringify(artifact.provenance, null, 2)}</pre>
      </details>
    </header>
    <main className="qa-reader" onPointerOver={(event) => setHelp((event.target as Element).closest<HTMLElement>("[data-help]")?.dataset.help ?? null)} onPointerLeave={() => setHelp(null)}
      onClickCapture={(event) => {
        const link = (event.target as Element).closest<HTMLElement>(".markdown-preview [data-local-path], .markdown-preview a[href]");
        if (!link) return;
        const target = link.dataset.localPath ?? link.getAttribute("href") ?? "";
        if (isQaSameDocumentFragment(target)) return;
        event.preventDefault(); event.stopPropagation();
        setStatus(`QA boundary: external/document destination ${target} is inert. No resolver, IPC or disk operation was called.`);
      }}>
      <section className="pane center-pane"><ProjectCenterView {...readerProps} /></section>
    </main>
    <footer className="qa-status" role="status" aria-live="polite">{help ?? status}</footer>
  </div>;
}
