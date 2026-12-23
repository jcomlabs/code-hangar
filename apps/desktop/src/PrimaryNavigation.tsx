import { useContext } from "react";
import { ArchiveRestore, FolderOpen, ScanSearch, Settings } from "lucide-react";
import { FileActionsHelpContext, recoveryNavigationHelp } from "./fileActionsHelp";
import { discoverViewLabel, SECTION_LABELS, type DiscoverView, type PrimaryView } from "./workspaceRoute";
import { workspaceSection } from "./workspaceJourney";

/**
 * A count shown on the Settings button, for example requests waiting there.
 * The shell supplies the words, so this shared navigation holds no
 * edition-specific text.
 */
export interface NavCountBadge {
  count: number;
  /** Read after the label by screen readers, e.g. "2 requests waiting". */
  label: string;
  /** Added to the button's hover help: what is waiting and where. */
  help: string;
}

/** Settings hover help without edition-specific tabs; the shell passes its own. */
export const LOCAL_SETTINGS_HELP = "Appearance, help, project folders, protected files and system.";

export function navCountBadgeText(count: number): string {
  return count > 99 ? "99+" : String(Math.max(0, Math.floor(count)));
}

export function PrimaryNavButtons({ primaryView, discoverView = "projects", iconsOnly, disabled,
  onOverview, onDiscover, onRecovery, onSettings, settingsBadge = null, settingsHelp = LOCAL_SETTINGS_HELP }: {
  primaryView: PrimaryView;
  discoverView?: DiscoverView;
  iconsOnly?: boolean;
  disabled?: boolean;
  onOverview: () => void;
  onDiscover: () => void;
  onRecovery: () => void;
  onSettings: () => void;
  /** Shown on Settings only while its count is above zero. */
  settingsBadge?: NavCountBadge | null;
  /** Hover help for Settings. The shell adds its edition's tabs (the AI Connector adds AI). */
  settingsHelp?: string;
}) {
  const selected = workspaceSection(primaryView, discoverView);
  const fileActions = useContext(FileActionsHelpContext);
  const destinations = [
    { id: "projects", label: SECTION_LABELS.projects, Icon: FolderOpen, run: onOverview, help: "Your projects, what your AI tools changed and the docs that explain them." },
    { id: "review", label: SECTION_LABELS.review, Icon: ScanSearch, run: onDiscover, help: fileActions ? "See what takes space and what removing it would affect. Nothing changes until you confirm." : "See what takes space and what removing it would affect." },
    { id: "recovery", label: SECTION_LABELS.recovery, Icon: ArchiveRestore, run: onRecovery, help: recoveryNavigationHelp(fileActions) },
    { id: "settings", label: SECTION_LABELS.settings, Icon: Settings, run: onSettings, help: settingsHelp }
  ];
  const badge = settingsBadge && settingsBadge.count > 0 ? settingsBadge : null;
  return <>{destinations.map(({ id, label, Icon, run, help }) => {
    const shownBadge = id === "settings" ? badge : null;
    return <button
      key={id} disabled={disabled} className={`${selected === id ? "active" : ""}${id === "settings" ? " secondary-navigation" : ""}${shownBadge ? " has-count-badge" : ""}`}
      type="button" data-journey={id} onClick={run} aria-label={shownBadge ? `${label}, ${shownBadge.label}` : label} aria-current={selected === id ? "page" : undefined}
      data-help={disabled ? "Exit Viewer first to use the rest of Code Hangar." : shownBadge ? `${help} ${shownBadge.help}` : help}
    ><Icon size={16} />{iconsOnly ? null : <span>{label}</span>}{shownBadge ? <span className="nav-count-badge" aria-hidden="true">{navCountBadgeText(shownBadge.count)}</span> : null}</button>;
  })}</>;
}

export function JourneyNavigation({ primaryView, discoverView, hasProject, onOverview, onDiscover, onReview, onUnavailable }: {
  primaryView: PrimaryView;
  discoverView: DiscoverView;
  hasProject: boolean;
  onOverview: () => void;
  onDiscover: (view: DiscoverView) => void;
  onReview: () => void;
  /** Told why the first tab can't open yet, when it is pressed anyway. */
  onUnavailable?: (reason: string) => void;
}) {
  const review = workspaceSection(primaryView, discoverView) === "review";
  const destinations: { label: string; view: DiscoverView; help: string }[] = review
    ? [
        { label: discoverViewLabel("organize"), view: "organize", help: "See where your projects and model files take space. Nothing changes here." },
        { label: discoverViewLabel("assets"), view: "assets", help: "Media, model and data files that nothing in your projects links to. A hint, not a delete list." },
        { label: discoverViewLabel("duplicates"), view: "duplicates", help: "Find files that look the same across your projects. Nothing is moved or deleted here." }
      ]
    : [
        { label: discoverViewLabel("projects"), view: "projects", help: "Find projects and AI conversations that your AI apps keep on this PC, then choose what to add." },
        { label: discoverViewLabel("search"), view: "search", help: "Search the words inside your project docs, and inside code or AI conversations if you choose. Private and protected files are never read." },
        { label: discoverViewLabel("lost"), view: "lost", help: "Projects you've added that look untouched. A reason to look, not a reason to delete." }
      ];
  const firstHelp = review
    ? hasProject
      ? "See what this project shares, what depends on it and what's private. Checking changes nothing."
      : "Pick a project in the sidebar first."
    : "Your projects at a glance: new AI work to review, recent file changes and scan status.";
  // Cleanup check needs a project. The tab stays reachable by keyboard so its
  // reason can be read: a disabled button is skipped by Tab and says nothing.
  const firstUnavailable = review && !hasProject;
  return <nav className="tool-subnav" aria-label={review ? "Review & clean tools" : "Project tools"}>
    <button type="button" aria-disabled={firstUnavailable ? true : undefined}
      className={primaryView === (review ? "review" : "overview") ? "active" : ""}
      data-help={firstHelp}
      onClick={firstUnavailable ? () => onUnavailable?.(firstHelp) : review ? onReview : onOverview}>{review ? "Cleanup check" : "Overview"}</button>
    {destinations.map(({ label, view, help }) => <button key={view} type="button"
      className={primaryView === "discover" && discoverView === view ? "active" : ""}
      data-help={help}
      onClick={() => onDiscover(view)}>{label}</button>)}
  </nav>;
}
