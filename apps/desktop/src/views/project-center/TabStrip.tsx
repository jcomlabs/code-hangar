import { X } from "lucide-react";
import { useEffect, useRef } from "react";

import type { TabStripProps } from "./types";
import { activeTabScrollLeft } from "./tabVisibility";

export function TabStrip({
  tabs,
  activeNodeId,
  draggedTabNodeId,
  tabDropTargetNodeId,
  showTabMenu,
  suppressNextTabClick,
  openNode,
  startTabPointerDrag,
  closeTab
}: TabStripProps) {
  const stripRef = useRef<HTMLDivElement>(null);
  const activeTabRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const strip = stripRef.current;
    const active = activeTabRef.current;
    if (!strip || !active || draggedTabNodeId !== null) return;
    const reveal = () => {
      const viewport = strip.getBoundingClientRect();
      const tab = active.getBoundingClientRect();
      strip.scrollLeft = activeTabScrollLeft({
        scrollLeft: strip.scrollLeft, clientWidth: strip.clientWidth, scrollWidth: strip.scrollWidth,
        viewportLeft: viewport.left + strip.clientLeft, tabLeft: tab.left, tabRight: tab.right
      });
    };
    reveal();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(reveal);
    observer?.observe(strip);
    return () => observer?.disconnect();
  }, [activeNodeId, tabs, draggedTabNodeId]);
  if (tabs.length === 0) return null;
  return (
    <div className="tab-strip" ref={stripRef} role="group" aria-label="Open files">
      {tabs.map((tab) => (
        <div
          className={[
            "tab",
            activeNodeId === tab.nodeId ? "active" : "",
            draggedTabNodeId === tab.nodeId ? "dragging" : "",
            tabDropTargetNodeId === tab.nodeId && draggedTabNodeId !== tab.nodeId ? "drop-target" : ""
          ]
            .filter(Boolean)
            .join(" ")}
          key={tab.nodeId}
          ref={activeNodeId === tab.nodeId ? activeTabRef : undefined}
          data-node-id={tab.nodeId}
          onContextMenu={(event) => showTabMenu(tab, event)}
        >
          <button
            className="tab-main"
            type="button"
            aria-current={activeNodeId === tab.nodeId ? "page" : undefined}
            data-help={`Show ${tab.label}. Drag to reorder the tabs; right-click for more options.`}
            onClick={() => {
              if (suppressNextTabClick()) return;
              openNode(tab.nodeId);
            }}
            onPointerDown={(event) => startTabPointerDrag(tab, event)}
          >
            <span>{tab.label}</span>
          </button>
          <button className="tab-close" type="button" aria-label={`Close tab ${tab.label}`} draggable={false} data-help={`Close the tab for ${tab.label}. The file doesn't change.`} onClick={() => void closeTab(tab.nodeId)}>
            <X size={12} />
          </button>
        </div>
      ))}
    </div>
  );
}
