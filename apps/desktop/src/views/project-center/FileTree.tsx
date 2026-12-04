import { createContext, memo, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, MouseEvent, ReactNode } from "react";
import {
  ArrowDown,
  ArrowUp,
  CaseSensitive,
  ChevronDown,
  ChevronRight,
  ChevronsDownUp,
  Clock,
  CloudOff,
  Database,
  FileArchive,
  FileAudio,
  FileCode,
  FileCog,
  FileImage,
  FileJson,
  FileQuestion,
  FileSpreadsheet,
  FileText,
  FileType,
  FileVideo,
  Files,
  Folder,
  HardDrive,
  Lock,
  RefreshCcw,
  Search,
  Sparkles,
  X
} from "lucide-react";

import { aiToolFile } from "../../ai-tool-files";
import { foldSearchText } from "../../projectVisibility";
import { ConceptHelp } from "../../BeginnerHelp";
import type { NavItem } from "../../types";
import { SectionTitle, formatBytes } from "../../ui";
import { DEFAULT_TREE_SORT, DEFAULT_TREE_SORT_DIR } from "./types";
import type { TreePage, TreeSort, TreeSortKey } from "./types";
import { isTreeNavigationKey, loadedTreeKeyboardRows, treeKeyboardAction, treeTabStop, type TreeKeyboardRow } from "./treeKeyboard";
import { TreeMoveMarksContext, treeItemDisplaySize, treeMoveMark } from "./treeMoveMarks";

/** Refresh only one visible expanded branch at a time. Filtering must stay a
 * loaded-tree operation, and a failed read requires an explicit retry. */
export function nextTreeFolderToLoad(rows: readonly TreeKeyboardRow[], pages: Record<string, TreePage>, loading: ReadonlySet<string>, filtering: boolean) {
  if (filtering || loading.size > 0) return null;
  return rows.find((row) => row.directory && row.expanded
    && !pages[String(row.id)]?.error
    && (!pages[String(row.id)] || pages[String(row.id)].loaded === false))?.id ?? null;
}

interface TreeKeyboardBinding {
  tabStop: number | null;
  register: (id: number, element: HTMLDivElement | null) => void;
  focus: (id: number) => void;
  rememberFocus: (id: number) => void;
  onKeyDown: (event: KeyboardEvent<HTMLDivElement>, item: NavItem) => void;
}

const TreeKeyboardContext = createContext<TreeKeyboardBinding | null>(null);

// The three optional sort keys, in toolbar order. "default" (curated inventory
// order) is the off-state you return to by cycling a pill past its two directions.
const TREE_SORT_PILLS: { key: Exclude<TreeSortKey, "default">; label: string; icon: ReactNode; help: string }[] = [
  {
    key: "name",
    label: "Name",
    icon: <CaseSensitive size={13} />,
    help: "Sort by name, A to Z. Click again for Z to A, and a third time to go back to the usual order."
  },
  {
    key: "date",
    label: "Date",
    icon: <Clock size={13} />,
    help: "Sort by date changed, newest first. Click again for oldest first, and a third time to go back to the usual order."
  },
  {
    key: "size",
    label: "Size",
    icon: <HardDrive size={13} />,
    help: "Sort by size, largest first: space on disk for folders, file size for files. Click again for smallest first, and a third time for the usual order."
  }
];

export interface FileTreeEmptyCopy {
  kind: "empty" | "filter" | "hidden";
  title: string;
  body: string;
  action: "clear-filter" | "show-all" | null;
}

export function fileTreeEmptyCopy({
  rootItemCount,
  visibleRootCount,
  showFolders,
  showFiles,
  query
}: {
  rootItemCount: number;
  visibleRootCount: number;
  showFolders: boolean;
  showFiles: boolean;
  query: string;
}): FileTreeEmptyCopy | null {
  if (visibleRootCount > 0) return null;
  if (!showFolders && !showFiles) {
    return {
      kind: "hidden",
      title: "Nothing to show",
      body: "Folders and files are both turned off under Show.",
      action: "show-all"
    };
  }
  const normalizedQuery = query.trim();
  if (normalizedQuery) {
    return {
      kind: "filter",
      title: "No matches",
      body: `Nothing in the folders loaded so far matches "${normalizedQuery}". To search the whole project, use Quick open (Ctrl+P).`,
      action: "clear-filter"
    };
  }
  if (rootItemCount === 0) {
    return {
      kind: "empty",
      title: "No files yet",
      body: "Code Hangar hasn't scanned any files or folders in this project yet.",
      action: null
    };
  }
  return {
    kind: "hidden",
    title: "Nothing to show",
    body: "Your choices under Show hide everything at the top of this project.",
    action: "show-all"
  };
}

/** Open one file using its full project membership. Returning false keeps
 * directories and placeholder rows from accidentally entering file preview. */
export function openTreeFile(
  item: Pick<NavItem, "itemKind" | "nodeId" | "projectId">,
  openNode: (nodeId: number, projectId: number) => void
) {
  if (item.itemKind === "directory" || !item.nodeId) return false;
  openNode(item.nodeId, item.projectId);
  return true;
}

export const ProjectFileTree = memo(function ProjectFileTree({
  rootTreeItems,
  activeNodeId,
  expandedTree,
  treePages,
  treeLoading,
  toggleExpandedTree,
  loadTreeChildren,
  continueSubtreeScan,
  explainFolder,
  showTreeMenu,
  showProtectedMetadata,
  openNode
}: {
  rootTreeItems: NavItem[];
  activeNodeId: number | null;
  expandedTree: Set<number>;
  treePages: Record<string, TreePage>;
  treeLoading: Set<string>;
  toggleExpandedTree: (navId: number) => void;
  loadTreeChildren: (parentNavId: number | null, options?: { append?: boolean; offset?: number }) => void | Promise<unknown>;
  continueSubtreeScan: (navId: number) => void;
  explainFolder: (item: NavItem) => void;
  showTreeMenu: (item: NavItem, event: MouseEvent<HTMLElement>) => void;
  showProtectedMetadata: boolean;
  openNode: (nodeId: number, projectId: number) => void;
}) {
  const [treeShowFolders, setTreeShowFolders] = useState(true);
  const [treeShowFiles, setTreeShowFiles] = useState(true);
  const [treeSort, setTreeSort] = useState<TreeSort>(DEFAULT_TREE_SORT);
  const [treeFilter, setTreeFilter] = useState("");
  // When a filter is active, keep a node if its own name matches OR a loaded
  // descendant matches — so the path to each match stays visible. Operates on
  // already-loaded nodes only; deep matches in unloaded folders need Quick Open.
  const filterKeep = useMemo(
    () => (treeFilter.trim() ? buildTreeFilterKeep(rootTreeItems, treePages, treeFilter) : null),
    [treeFilter, rootTreeItems, treePages]
  );
  const sortedRootTreeItems = useMemo(
    () => visibleTreeItems(rootTreeItems, treeShowFolders, treeShowFiles, treeSort, filterKeep),
    [filterKeep, rootTreeItems, treeShowFiles, treeShowFolders, treeSort]
  );
  const keyboardRows = useMemo(() => loadedTreeKeyboardRows(
    sortedRootTreeItems,
    (item) => visibleTreeItems(treePages[String(item.id)]?.items ?? item.children, treeShowFolders, treeShowFiles, treeSort, filterKeep),
    (item) => filterKeep ? filterKeep.has(item.id) : expandedTree.has(item.id)
  ), [sortedRootTreeItems, treePages, treeShowFolders, treeShowFiles, treeSort, filterKeep, expandedTree]);
  const [focusedNavId, setFocusedNavId] = useState<number | null>(null);
  const previousRowsRef = useRef(keyboardRows);
  const rowElementsRef = useRef(new Map<number, HTMLDivElement>());
  const treeHasFocusRef = useRef(false);
  const selectedNodeRef = useRef<number | null>(null);
  const tabStop = treeTabStop(keyboardRows, focusedNavId, activeNodeId, previousRowsRef.current);
  const folderToLoad = nextTreeFolderToLoad(keyboardRows, treePages, treeLoading, filterKeep !== null);

  useEffect(() => {
    if (folderToLoad !== null) void loadTreeChildren(folderToLoad);
  }, [folderToLoad, loadTreeChildren]);

  const focusRow = (id: number) => {
    setFocusedNavId(id);
    const row = rowElementsRef.current.get(id);
    row?.focus({ preventScroll: true });
    row?.querySelector(".tree-row")?.scrollIntoView({ block: "nearest" });
  };

  useEffect(() => {
    previousRowsRef.current = keyboardRows;
    if (focusedNavId !== tabStop) setFocusedNavId(tabStop);
    // This also covers the last "Show next items" button disappearing after
    // a page loads. Retain a real tree entry instead of dropping focus to body.
    if (tabStop !== null && treeHasFocusRef.current && document.activeElement === document.body) {
      const row = rowElementsRef.current.get(tabStop);
      row?.focus({ preventScroll: true });
      row?.querySelector(".tree-row")?.scrollIntoView({ block: "nearest" });
    }
    // A file opened via Quick Open/link navigation becomes the next keyboard
    // entry point once its ancestors load. Reveal it without stealing focus.
    if (selectedNodeRef.current !== activeNodeId) {
      const selected = keyboardRows.find((row) => row.nodeId === activeNodeId);
      if (selected) {
        selectedNodeRef.current = activeNodeId;
        setFocusedNavId(selected.id);
        rowElementsRef.current.get(selected.id)?.querySelector(".tree-row")?.scrollIntoView({ block: "nearest" });
      }
    }
  }, [activeNodeId, focusedNavId, keyboardRows, tabStop]);

  const keyboard: TreeKeyboardBinding = {
    tabStop,
    register: (id, element) => {
      if (element) rowElementsRef.current.set(id, element);
      else rowElementsRef.current.delete(id);
    },
    focus: focusRow,
    rememberFocus: setFocusedNavId,
    onKeyDown: (event, item) => {
      if (event.target !== event.currentTarget || event.altKey || event.ctrlKey || event.metaKey) return;
      if (!isTreeNavigationKey(event.key)) return;
      const action = treeKeyboardAction(keyboardRows, item.id, event.key, filterKeep !== null);
      event.preventDefault();
      event.stopPropagation();
      if (action.kind === "none") return;
      if (action.kind === "focus") focusRow(action.id);
      else if (action.kind === "expand" || action.kind === "collapse") {
        toggleExpandedTree(item.id);
        if (action.kind === "expand" && !treePages[String(item.id)]) void loadTreeChildren(item.id);
      } else if (item.itemKind === "directory") {
        explainFolder(item);
        if (!filterKeep) {
          toggleExpandedTree(item.id);
          if (!expandedTree.has(item.id) && !treePages[String(item.id)]) void loadTreeChildren(item.id);
        }
      } else openTreeFile(item, openNode);
    }
  };
  const emptyCopy = fileTreeEmptyCopy({
    rootItemCount: rootTreeItems.length,
    visibleRootCount: sortedRootTreeItems.length,
    showFolders: treeShowFolders,
    showFiles: treeShowFiles,
    query: treeFilter
  });
  // The Show menu is a native <details>; it only closes on its own summary, so a
  // click anywhere else or Escape closes it too.
  const viewOptionsRef = useRef<HTMLDetailsElement>(null);
  useEffect(() => {
    const close = (event: Event) => {
      const menu = viewOptionsRef.current;
      if (!menu?.open) return;
      if (event.type === "keydown" ? (event as globalThis.KeyboardEvent).key === "Escape" : !menu.contains(event.target as Node)) menu.open = false;
    };
    document.addEventListener("pointerdown", close);
    document.addEventListener("keydown", close);
    return () => {
      document.removeEventListener("pointerdown", close);
      document.removeEventListener("keydown", close);
    };
  }, []);
  // Collapse every currently-open folder (reuses the per-node toggle, so no extra
  // state plumbing); a one-click way to reset orientation after drilling deep.
  const collapseAllTree = () => {
    for (const navId of expandedTree) toggleExpandedTree(navId);
  };

  // One pill = one 3-state cycle: off → primary direction → reversed → off (curated).
  const cycleTreeSort = (key: Exclude<TreeSortKey, "default">) => {
    setTreeSort((current) => {
      const primary = DEFAULT_TREE_SORT_DIR[key];
      if (current.key !== key) return { key, dir: primary };
      if (current.dir === primary) return { key, dir: primary === "asc" ? "desc" : "asc" };
      return DEFAULT_TREE_SORT;
    });
  };

  return (
    <div className="file-tree" onFocusCapture={() => { treeHasFocusRef.current = true; }} onBlurCapture={(event) => {
      if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget as Node)) treeHasFocusRef.current = false;
    }}>
      <div className="file-tree-header">
        <SectionTitle icon={<Database size={15} />} label="File tree" trailing={<ConceptHelp concept="fileTree" />} />
        <div className="tree-toolbar" aria-label="File tree display and sort controls">
          <details className="tree-view-options" ref={viewOptionsRef}>
            <summary data-help="Choose whether the tree shows folders, files or both.">
              <Files size={13} /> Show
            </summary>
            <div className="tree-view-options-popover">
              <button className={treeShowFolders ? "active" : ""} type="button" aria-pressed={treeShowFolders} onClick={() => setTreeShowFolders((value) => !value)} data-help="Show or hide folders in the tree. On by default.">
                <Folder size={13} /> Folders
              </button>
              <button className={treeShowFiles ? "active" : ""} type="button" aria-pressed={treeShowFiles} onClick={() => setTreeShowFiles((value) => !value)} data-help="Show or hide files in the tree. On by default.">
                <Files size={13} /> Files
              </button>
            </div>
          </details>
          <span className="tree-toolbar-divider" aria-hidden="true" />
          <span className="tree-toolbar-label">Sort</span>
          {TREE_SORT_PILLS.map((pill) => {
            const active = treeSort.key === pill.key;
            return (
              <button
                key={pill.key}
                className={`tree-sort-pill${active ? " active" : ""}`}
                type="button"
                aria-pressed={active}
                onClick={() => cycleTreeSort(pill.key)}
                data-help={pill.help}
              >
                {pill.icon} {pill.label}
                {active ? (
                  treeSort.dir === "asc"
                    ? <ArrowUp className="tree-sort-dir" size={12} />
                    : <ArrowDown className="tree-sort-dir" size={12} />
                ) : null}
              </button>
            );
          })}
        </div>
        <div className="tree-filter">
          <Search className="tree-filter-icon" size={13} aria-hidden="true" />
          <input
            type="text"
            className="tree-filter-input"
            value={treeFilter}
            placeholder="Filter by name…"
            aria-label="Filter the file tree by name"
            spellCheck={false}
            data-help="Show only files and folders whose names match. It looks only in folders the tree has loaded; to search the whole project, use Quick open (Ctrl+P)."
            onChange={(event) => setTreeFilter(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape" && treeFilter) {
                event.preventDefault();
                setTreeFilter("");
              }
            }}
          />
          {treeFilter ? (
            <button className="tree-filter-clear" type="button" aria-label="Clear the file tree filter" data-help="Clear the file tree filter." onClick={() => setTreeFilter("")}>
              <X size={13} />
            </button>
          ) : null}
          <button className="tree-filter-collapse" type="button" aria-label="Collapse all folders" data-help="Collapse every open folder in the file tree." onClick={collapseAllTree} disabled={expandedTree.size === 0}>
            <ChevronsDownUp size={13} />
          </button>
        </div>
      </div>
      {sortedRootTreeItems.length ? (
        <TreeKeyboardContext.Provider value={keyboard}>
        <Tree
          items={sortedRootTreeItems}
          activeNodeId={activeNodeId}
          expanded={expandedTree}
          filterKeep={filterKeep}
          pages={treePages}
          loading={treeLoading}
          onToggle={async (item) => {
            toggleExpandedTree(item.id);
            if (!expandedTree.has(item.id) && !treePages[String(item.id)]) {
              await loadTreeChildren(item.id);
            }
          }}
          onLoadMore={(parentNavId, currentCount) => { void loadTreeChildren(parentNavId, { append: true, offset: currentCount }); }}
          onContinueScan={(item) => void continueSubtreeScan(item.id)}
          onExplainFolder={(item) => void explainFolder(item)}
          onContextMenu={showTreeMenu}
          showProtectedMetadata={showProtectedMetadata}
          onOpen={openNode}
          showFolders={treeShowFolders}
          showFiles={treeShowFiles}
          sort={treeSort}
        />
        </TreeKeyboardContext.Provider>
      ) : emptyCopy ? (
        <div className={`file-tree-empty ${emptyCopy.kind}`} role="status">
          <FileQuestion size={20} />
          <strong>{emptyCopy.title}</strong>
          <span>{emptyCopy.body}</span>
          {emptyCopy.action === "clear-filter" ? (
            <button className="secondary-button compact" type="button" data-help="Clear the filter and show the whole tree again." onClick={() => setTreeFilter("")}>Clear filter</button>
          ) : emptyCopy.action === "show-all" ? (
            <button className="secondary-button compact" type="button" data-help="Turn folders and files back on in the tree." onClick={() => {
              setTreeShowFolders(true);
              setTreeShowFiles(true);
            }}>Show all</button>
          ) : null}
        </div>
      ) : null}
      {treePages.root?.error ? <div className="tree-loading" role="alert">Couldn't load the top of the file tree: {treePages.root.error}</div> : null}
      {treePages.root?.hasMore || treePages.root?.error ? (
        <button className="tree-more" type="button" disabled={treeLoading.has("root")} data-help="Show more items at the top of the tree, or try again after an error. Items already shown stay, and nothing is scanned or changed." onClick={() => {
          setFocusedNavId(keyboardRows.at(-1)?.id ?? null);
          void loadTreeChildren(null, { append: true, offset: treePages.root?.nextOffset ?? treePages.root?.items.length ?? 0 });
        }}>
          {treeLoading.has("root") ? "Loading…" : treePages.root?.error ? "Retry the list" : "Show more"}
        </button>
      ) : null}
    </div>
  );
});

export const Tree = memo(function Tree({
  items,
  activeNodeId,
  expanded,
  filterKeep,
  pages,
  loading,
  onToggle,
  onLoadMore,
  onContinueScan,
  onExplainFolder,
  onContextMenu,
  showProtectedMetadata,
  onOpen,
  showFolders,
  showFiles,
  sort,
  level = 1,
  insideMoved = false
}: {
  items: NavItem[];
  activeNodeId: number | null;
  expanded: Set<number>;
  /** When non-null, only nav ids in this set render (a name match or an ancestor of one). */
  filterKeep: Set<number> | null;
  pages: Record<string, TreePage>;
  loading: Set<string>;
  onToggle: (item: NavItem) => void | Promise<void>;
  onLoadMore: (parentNavId: number, currentCount: number) => void | Promise<void>;
  onContinueScan: (item: NavItem) => void;
  onExplainFolder: (item: NavItem) => void;
  onContextMenu: (item: NavItem, event: MouseEvent<HTMLElement>) => void;
  showProtectedMetadata: boolean;
  onOpen: (nodeId: number, projectId: number) => void;
  showFolders: boolean;
  showFiles: boolean;
  sort: TreeSort;
  level?: number;
  /** These rows are inside a folder that moved to Recovery. */
  insideMoved?: boolean;
}) {
  const visibleItems = useMemo(
    () => visibleTreeItems(items, showFolders, showFiles, sort, filterKeep),
    [items, showFiles, showFolders, sort, filterKeep]
  );
  return (
    <div className="tree" role={level === 1 ? "tree" : "group"} aria-label={level === 1 ? "Loaded project files" : undefined}>
      {visibleItems.map((item, index) => (
        <TreeNode
          key={item.id}
          item={item}
          activeNodeId={activeNodeId}
          expanded={expanded}
          filterKeep={filterKeep}
          pages={pages}
          loading={loading}
          onToggle={onToggle}
          onLoadMore={onLoadMore}
          onContinueScan={onContinueScan}
          onExplainFolder={onExplainFolder}
          onContextMenu={onContextMenu}
          showProtectedMetadata={showProtectedMetadata}
          onOpen={onOpen}
          showFolders={showFolders}
          showFiles={showFiles}
          sort={sort}
          level={level}
          position={index + 1}
          siblingCount={visibleItems.length}
          insideMoved={insideMoved}
        />
      ))}
    </div>
  );
});

const TreeNode = memo(function TreeNode({
  item,
  activeNodeId,
  expanded,
  filterKeep,
  pages,
  loading,
  onToggle,
  onLoadMore,
  onContinueScan,
  onExplainFolder,
  onContextMenu,
  showProtectedMetadata,
  onOpen,
  showFolders,
  showFiles,
  sort,
  level,
  position,
  siblingCount,
  insideMoved = false
}: {
  item: NavItem;
  activeNodeId: number | null;
  expanded: Set<number>;
  filterKeep: Set<number> | null;
  pages: Record<string, TreePage>;
  loading: Set<string>;
  onToggle: (item: NavItem) => void | Promise<void>;
  onLoadMore: (parentNavId: number, currentCount: number) => void | Promise<void>;
  onContinueScan: (item: NavItem) => void;
  onExplainFolder: (item: NavItem) => void;
  onContextMenu: (item: NavItem, event: MouseEvent<HTMLElement>) => void;
  showProtectedMetadata: boolean;
  onOpen: (nodeId: number, projectId: number) => void;
  showFolders: boolean;
  showFiles: boolean;
  sort: TreeSort;
  level: number;
  position: number;
  siblingCount: number;
  insideMoved?: boolean;
}) {
  const keyboard = useContext(TreeKeyboardContext);
  const moveMark = treeMoveMark(useContext(TreeMoveMarksContext), item, insideMoved);
  // While filtering, force-open the path to matches (without mutating the real
  // expanded state) so results are visible; otherwise honor the user's toggles.
  const isOpen = filterKeep ? filterKeep.has(item.id) : expanded.has(item.id);
  const fileVisual = item.itemKind === "directory" ? null : fileVisualForName(item.displayName || item.path);
  const aiTool = item.itemKind === "directory" ? null : aiToolFile(item.path || item.displayName);
  const labelClassName = [
    "tree-label",
    fileVisual?.previewable ? "tree-file-previewable" : "",
    fileVisual ? `tree-file-${fileVisual.kind}` : ""
  ].filter(Boolean).join(" ");
  const cloudHelp = item.cloudOnly
    ? " Online-only file (not downloaded): Code Hangar shows its name and size but never downloads it."
    : "";
  const rowHelp = item.itemKind === "directory"
    ? `Folder ${item.displayName}. Click to open it and see a summary; right-click for more actions. ${item.displayPath || item.path}`
    : `File ${item.displayName}.${cloudHelp} ${fileVisual?.previewable && !item.cloudOnly ? "Code Hangar can usually show it as text." : "Code Hangar may not be able to show it; right-click to open it in Windows instead."} Right-click for more actions. ${item.displayPath || item.path}`;
  const childPage = pages[String(item.id)];
  const childItems = childPage?.items ?? item.children;
  const childLoading = loading.has(String(item.id));
  const childrenUnloaded = !childPage || childPage.loaded === false;

  return (
    <div
      className="tree-node"
      role="treeitem"
      aria-label={item.displayName}
      aria-level={level}
      aria-posinset={position}
      aria-setsize={siblingCount}
      aria-expanded={item.itemKind === "directory" ? isOpen : undefined}
      aria-selected={item.nodeId != null && item.nodeId === activeNodeId}
      aria-busy={item.itemKind === "directory" && childLoading ? true : undefined}
      tabIndex={keyboard?.tabStop === item.id ? 0 : -1}
      data-tree-nav-id={item.id}
      ref={(element) => keyboard?.register(item.id, element)}
      onFocus={(event) => { if (event.target === event.currentTarget) keyboard?.rememberFocus(item.id); }}
      onKeyDown={(event) => keyboard?.onKeyDown(event, item)}
      onContextMenu={(event) => {
        if (event.target === event.currentTarget) onContextMenu(item, event);
      }}
    >
      <div className={`tree-row ${item.nodeId === activeNodeId ? "selected" : ""} ${showProtectedMetadata && (item.isSensitive || item.protectedLevel) ? "protected-visible" : ""}`} data-tree-node-id={item.nodeId ?? undefined} data-help={rowHelp} onContextMenu={(event) => onContextMenu(item, event)}>
        {item.itemKind === "directory" ? (
          <button className="tree-chevron" type="button" tabIndex={-1} onClick={() => { keyboard?.focus(item.id); void onToggle(item); }} aria-label={isOpen ? `Collapse ${item.displayName}` : `Expand ${item.displayName}`} data-help={`${isOpen ? "Close" : "Open"} folder ${item.displayName}. The Left and Right arrow keys do the same.`}>
            {isOpen ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          </button>
        ) : (
          <span className="tree-spacer" />
        )}
        <button
          className={labelClassName}
          type="button"
          tabIndex={-1}
          data-help={item.itemKind === "directory" ? `Open folder ${item.displayName} and see a summary of it.` : `${fileVisual?.previewable ? "Open" : "Select"} ${item.displayName}. ${fileVisual?.description ?? "Unknown file type."}`}
          onClick={() => {
            keyboard?.focus(item.id);
            if (item.itemKind === "directory") {
              onExplainFolder(item);
              void onToggle(item);
              return;
            }
            openTreeFile(item, onOpen);
          }}
        >
          {item.itemKind === "directory" ? <Folder size={14} /> : fileVisual?.icon ?? <FileQuestion size={14} />}
          <span>{item.displayName}</span>
        </button>
        <span className="tree-meta">
          {item.cloudOnly ? (
            <span className="tree-cloud-only" title="Online-only file (not downloaded). Code Hangar never downloads it.">
              <CloudOff size={12} /> Online-only
            </span>
          ) : null}
          {moveMark === "moved" ? (
            <span className="tree-size tree-moved" data-help="Moved to the recovery folder. Restore it from Recovery. This row goes when the project is scanned again.">
              Moved to Recovery
            </span>
          ) : treeItemDisplaySize(item) != null ? (
            <span
              className={`tree-size${moveMark === "stale" ? " tree-size-stale" : ""}`}
              data-help={moveMark === "stale"
                ? "Its size before the move, so it still counts what moved to Recovery. Re-scan the project to see its size now."
                : treeItemSizeHelp(item)}
            >
              {moveMark === "stale" ? "was " : ""}{formatBytes(treeItemDisplaySize(item) ?? 0)}{item.itemKind === "directory" && item.aggregateBytesPartial ? "+" : ""}
            </span>
          ) : null}
          {!item.fullyScanned || item.scanError ? <RefreshCcw size={12} /> : null}
          {aiTool ? <span className="tree-aitool" title={`${aiTool.tool} · ${aiTool.role}: ${aiTool.impact}`}><Sparkles size={12} /></span> : null}
          {item.isSensitive || item.protectedLevel ? <Lock size={12} /> : null}
        </span>
      </div>
      {item.itemKind === "directory" && (!item.fullyScanned || item.scanError) ? (
        <button className="tree-action" type="button" data-help={`Finish scanning ${item.displayName}. It wasn't fully scanned, so its sizes may be too low.`} onClick={() => onContinueScan(item)}>
          Continue scan
        </button>
      ) : null}
      {item.itemKind === "directory" && isOpen ? (
        <div className="tree-children">
          {childLoading ? <div className="tree-loading" role="status">Loading folder contents…</div> : null}
          {childPage?.error ? <div className="tree-loading" role="alert">Couldn't load this folder: {childPage.error}</div> : null}
          {!childLoading && !childPage?.error && childItems.length === 0 ? (
            <div className="tree-empty-folder">{childrenUnloaded
              ? "Not loaded yet"
              : item.collapseDefault
                ? "Kept as one item: Code Hangar doesn't list what's inside"
                : "Empty folder"}</div>
          ) : null}
          {childItems.length > 0 ? (
            <Tree
              items={childItems}
              activeNodeId={activeNodeId}
              expanded={expanded}
              filterKeep={filterKeep}
              pages={pages}
              loading={loading}
              onToggle={onToggle}
              onLoadMore={onLoadMore}
              onContinueScan={onContinueScan}
              onExplainFolder={onExplainFolder}
              onContextMenu={onContextMenu}
              showProtectedMetadata={showProtectedMetadata}
              onOpen={onOpen}
              showFolders={showFolders}
              showFiles={showFiles}
              sort={sort}
              level={level + 1}
              insideMoved={moveMark === "moved"}
            />
          ) : null}
          {childPage?.hasMore || childPage?.error || childrenUnloaded ? (
            <button className="tree-more" type="button" disabled={childLoading} data-help={`Show more of ${item.displayName}, or try again after an error. Items already shown stay, and nothing is scanned or changed.`} onClick={() => {
              keyboard?.rememberFocus(visibleTreeItems(childItems, showFolders, showFiles, sort, filterKeep).at(-1)?.id ?? item.id);
              void onLoadMore(item.id, pages[String(item.id)]?.nextOffset ?? pages[String(item.id)]?.items.length ?? 0);
            }}>
              {childLoading ? "Loading…" : childPage?.error ? "Retry folder" : childrenUnloaded ? "Load folder" : "Show more"}
            </button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
});

function treeItemSize(item: NavItem) {
  return treeItemDisplaySize(item) ?? 0;
}

function treeItemSizeHelp(item: NavItem) {
  if (item.itemKind === "directory") {
    return item.aggregateBytesPartial
      ? "Space this folder takes on disk. The + means it wasn't fully scanned, so the real size may be larger."
      : "Space this folder takes on disk, from its last scan.";
  }
  return "This file's size, from its last scan.";
}

// modifiedAt is a Unix-epoch-seconds string from the backend; missing/odd values
// sort as 0 (oldest) so they sink to the bottom when sorting newest-first.
function treeItemTime(item: NavItem) {
  const raw = item.modifiedAt;
  if (raw == null || raw === "") return 0;
  const value = Number(raw);
  return Number.isFinite(value) ? value : 0;
}

// Natural, case-insensitive name order so "file2" sorts before "file10".
function compareTreeName(left: NavItem, right: NavItem) {
  return left.displayName.localeCompare(right.displayName, undefined, { numeric: true, sensitivity: "base" });
}

function treeLogNoiseRank(item: NavItem) {
  const haystack = `${item.displayName} ${item.displayPath || ""} ${item.path || ""}`
    .replaceAll("\\", "/")
    .toLowerCase();
  const name = item.displayName.toLowerCase();
  return name === ".logs"
    || name === "logs"
    || name.endsWith(".log")
    || haystack.includes("/.logs/")
    || haystack.includes("/logs/")
    ? 1
    : 0;
}

function derateLogNoise(items: NavItem[]) {
  if (!items.some((item) => treeLogNoiseRank(item) > 0)) return items;
  return [...items.filter((item) => treeLogNoiseRank(item) === 0), ...items.filter((item) => treeLogNoiseRank(item) > 0)];
}

// Set of nav ids to keep for a filter query: a node whose name matches, plus
// every ancestor of a match (so the path to it stays visible). Walks only the
// already-loaded forest (root items + their paged/eager children).
export function buildTreeFilterKeep(roots: NavItem[], pages: Record<string, TreePage>, query: string): Set<number> {
  const keep = new Set<number>();
  // Folded, not lowercased. JavaScript's toLowerCase already handled capitals,
  // including accented ones, so typing "ACENTUAÇ" worked -- but typing
  // "acentuacao", which is what you reach for when the accent is a keystroke
  // away, matched nothing at all. Quick open and the database fold the same way.
  const needle = foldSearchText(query);
  if (!needle) return keep;
  const childrenOf = (item: NavItem): NavItem[] => pages[String(item.id)]?.items ?? item.children ?? [];
  const visit = (item: NavItem): boolean => {
    let descendantMatch = false;
    for (const child of childrenOf(item)) {
      if (visit(child)) descendantMatch = true;
    }
    if (foldSearchText(item.displayName).includes(needle) || descendantMatch) {
      keep.add(item.id);
      return true;
    }
    return false;
  };
  for (const root of roots) visit(root);
  return keep;
}

export function visibleTreeItems(items: NavItem[], showFolders: boolean, showFiles: boolean, sort: TreeSort, filterKeep?: Set<number> | null) {
  const filtered = items.filter(
    (item) => (item.itemKind === "directory" ? showFolders : showFiles) && (!filterKeep || filterKeep.has(item.id))
  );
  if (sort.key === "default") return derateLogNoise(filtered);
  const sign = sort.dir === "asc" ? 1 : -1;
  return [...filtered].sort((left, right) => {
    const noise = treeLogNoiseRank(left) - treeLogNoiseRank(right);
    if (noise !== 0) return noise;
    let primary: number;
    if (sort.key === "name") primary = compareTreeName(left, right);
    else if (sort.key === "size") primary = treeItemSize(left) - treeItemSize(right);
    else primary = treeItemTime(left) - treeItemTime(right);
    // Stable, readable tiebreaker: equal keys fall back to ascending name order.
    return sign * primary || compareTreeName(left, right);
  });
}

type FileVisualKind = "archive" | "audio" | "code" | "config" | "data" | "executable" | "image" | "markdown" | "spreadsheet" | "text" | "unknown" | "video";

interface FileVisual {
  kind: FileVisualKind;
  icon: ReactNode;
  previewable: boolean;
  description: string;
}

const TEXT_EXTENSIONS = new Set([
  "bat", "cmd", "conf", "cfg", "css", "csv", "dockerignore", "editorconfig", "env", "gitattributes",
  "gitignore", "html", "ini", "js", "jsx", "json", "jsonc", "log", "md", "mdx", "markdown", "ps1",
  "py", "rs", "sh", "sql", "toml", "ts", "tsx", "txt", "xml", "yaml", "yml"
]);
const MARKDOWN_EXTENSIONS = new Set(["md", "mdx", "markdown"]);
const JSON_EXTENSIONS = new Set(["json", "jsonc"]);
const CODE_EXTENSIONS = new Set(["bat", "c", "cmd", "cpp", "cs", "css", "go", "h", "html", "java", "js", "jsx", "kt", "lua", "php", "ps1", "py", "rb", "rs", "sh", "sql", "ts", "tsx"]);
const CONFIG_EXTENSIONS = new Set(["conf", "cfg", "dockerignore", "editorconfig", "env", "gitattributes", "gitignore", "ini", "lock", "toml", "yaml", "yml"]);
const IMAGE_EXTENSIONS = new Set(["avif", "bmp", "gif", "ico", "jpeg", "jpg", "png", "svg", "tif", "tiff", "webp"]);
const VIDEO_EXTENSIONS = new Set(["avi", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "webm", "wmv"]);
const AUDIO_EXTENSIONS = new Set(["aac", "flac", "m4a", "mp3", "ogg", "wav", "wma"]);
const ARCHIVE_EXTENSIONS = new Set(["7z", "br", "bz2", "gz", "rar", "tar", "tgz", "xz", "zip"]);
const SPREADSHEET_EXTENSIONS = new Set(["ods", "tsv", "xls", "xlsm", "xlsx"]);
const EXECUTABLE_EXTENSIONS = new Set(["app", "com", "dll", "exe", "msi"]);
const DATA_EXTENSIONS = new Set(["db", "parquet", "sqlite", "sqlite3"]);
const TEXT_LIKE_NAMES = new Set(["agents", "dockerfile", "license", "makefile", "readme"]);

function fileVisualForName(name: string): FileVisual {
  const normalized = name.toLowerCase();
  const baseName = normalized.split(/[\\/]/).pop() ?? normalized;
  const extension = baseName.includes(".") ? baseName.split(".").pop() ?? "" : "";
  const extensionOrName = extension || baseName;
  const previewable = TEXT_EXTENSIONS.has(extensionOrName) || TEXT_LIKE_NAMES.has(baseName);
  if (MARKDOWN_EXTENSIONS.has(extensionOrName) || baseName === "readme") {
    return { kind: "markdown", icon: <FileText size={14} />, previewable: true, description: "Markdown file you can read in Code Hangar." };
  }
  if (JSON_EXTENSIONS.has(extensionOrName)) {
    return { kind: "data", icon: <FileJson size={14} />, previewable: true, description: "JSON file you can read as text in Code Hangar." };
  }
  if (CODE_EXTENSIONS.has(extensionOrName)) {
    return { kind: "code", icon: <FileCode size={14} />, previewable: true, description: "Code file you can read as text in Code Hangar." };
  }
  if (CONFIG_EXTENSIONS.has(extensionOrName) || TEXT_LIKE_NAMES.has(baseName)) {
    return { kind: "config", icon: <FileCog size={14} />, previewable: true, description: "Settings or plain-text file you can read in Code Hangar, unless it's private." };
  }
  if (TEXT_EXTENSIONS.has(extensionOrName) || previewable) {
    return { kind: "text", icon: <FileType size={14} />, previewable: true, description: "Plain-text file you can read in Code Hangar." };
  }
  if (IMAGE_EXTENSIONS.has(extensionOrName)) {
    return { kind: "image", icon: <FileImage size={14} />, previewable: false, description: "Image. Open it in Windows to see it." };
  }
  if (VIDEO_EXTENSIONS.has(extensionOrName)) {
    return { kind: "video", icon: <FileVideo size={14} />, previewable: false, description: "Video. Open it in Windows to play it." };
  }
  if (AUDIO_EXTENSIONS.has(extensionOrName)) {
    return { kind: "audio", icon: <FileAudio size={14} />, previewable: false, description: "Audio. Open it in Windows to play it." };
  }
  if (ARCHIVE_EXTENSIONS.has(extensionOrName)) {
    return { kind: "archive", icon: <FileArchive size={14} />, previewable: false, description: "Archive. Code Hangar shows only its name and size." };
  }
  if (SPREADSHEET_EXTENSIONS.has(extensionOrName)) {
    return { kind: "spreadsheet", icon: <FileSpreadsheet size={14} />, previewable: false, description: "Spreadsheet. Open it in Windows or a spreadsheet app." };
  }
  if (EXECUTABLE_EXTENSIONS.has(extensionOrName)) {
    return { kind: "executable", icon: <FileCog size={14} />, previewable: false, description: "Program file. Code Hangar shows only its name and size, and never runs it." };
  }
  if (DATA_EXTENSIONS.has(extensionOrName)) {
    return { kind: "data", icon: <FileJson size={14} />, previewable: false, description: "Database or data file. Code Hangar shows only its name and size." };
  }
  return { kind: "unknown", icon: <FileQuestion size={14} />, previewable: false, description: "Unknown file type. Code Hangar may show only its name and size." };
}
