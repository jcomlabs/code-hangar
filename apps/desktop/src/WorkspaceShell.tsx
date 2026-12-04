import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";

import { PanelBoundary } from "./ErrorBoundary";

// Each pane wraps its children in a PanelBoundary (UI-8): a render error in one
// pane shows a small card there instead of replacing the whole window. The pane
// element itself stays, so layout and pane CSS are unchanged. A pane's collapse
// button is passed as `collapseButton` and rendered before the boundary, so a
// pane that breaks, even while collapsed, keeps its Show / Hide button.

export function Sidebar({
  children,
  collapsed = false,
  onScrolledChange,
  panelResetKey,
  collapseButton
}: {
  children: ReactNode;
  collapsed?: boolean;
  onScrolledChange?: (scrolled: boolean) => void;
  panelResetKey?: string;
  collapseButton?: ReactNode;
}) {
  const ref = useRef<HTMLElement>(null);
  const [scrolled, setScrolled] = useState(false);
  useEffect(() => {
    onScrolledChange?.(scrolled);
  }, [scrolled, onScrolledChange]);
  return (
    <aside
      ref={ref}
      className={`pane left-pane ${collapsed ? "pane-collapsed" : ""}`}
      onScroll={() => setScrolled((ref.current?.scrollTop ?? 0) > 240)}
    >
      {collapseButton}
      <PanelBoundary resetKey={panelResetKey}>{children}</PanelBoundary>
    </aside>
  );
}

export function ProjectWorkspace({
  children,
  className = "pane center-pane",
  panelResetKey
}: {
  children: ReactNode;
  className?: string;
  panelResetKey?: string;
}) {
  return <section className={className}><PanelBoundary resetKey={panelResetKey}>{children}</PanelBoundary></section>;
}

interface WorkspacePaneProps {
  children: ReactNode;
  collapsed?: boolean;
  scrollResetKey?: string;
  panelResetKey?: string;
  collapseButton?: ReactNode;
}

export function ToolWorkspace({ children, collapsed = false, scrollResetKey, panelResetKey, collapseButton }: WorkspacePaneProps) {
  const ref = useRef<HTMLElement>(null);
  useEffect(() => {
    if (scrollResetKey == null || !ref.current) return;
    ref.current.scrollTop = 0;
    ref.current.scrollLeft = 0;
  }, [scrollResetKey]);
  return <aside ref={ref} className={`pane right-pane ${collapsed ? "pane-collapsed" : ""}`}>{collapseButton}<PanelBoundary resetKey={panelResetKey}>{children}</PanelBoundary></aside>;
}

export function InspectorPane({ children, collapsed = false, panelResetKey, collapseButton }: WorkspacePaneProps) {
  return <aside className={`pane right-pane ${collapsed ? "pane-collapsed" : ""}`}>{collapseButton}<PanelBoundary resetKey={panelResetKey}>{children}</PanelBoundary></aside>;
}

export function WorkspaceGrid({
  mode,
  style,
  leftCollapsed = false,
  rightCollapsed = false,
  className = "",
  children
}: {
  mode: "project" | "tool";
  style: CSSProperties;
  leftCollapsed?: boolean;
  rightCollapsed?: boolean;
  className?: string;
  children: ReactNode;
}) {
  return <main className={`workspace workspace-${mode} ${leftCollapsed ? "left-collapsed" : ""} ${rightCollapsed ? "right-collapsed" : ""} ${className}`} style={style}>{children}</main>;
}
