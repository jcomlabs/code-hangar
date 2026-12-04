import { ChevronDown, TerminalSquare } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { CLI_SHORTCUT_COPY, cliShortcutPrimary } from "../cliShortcut";
import {
  cliShortcutButtonLabel,
  cliShortcutCanOpen,
  cliShortcutHelp,
  cliShortcutOthers,
  cliToolOptionLabel
} from "../cliShortcutPicker";
import type { CliShortcutState } from "../types";

/**
 * The project-page shortcut: one press starts the project's main tool inside its folder, and the
 * caret offers the project's other tools, the way to change them, and a fresh look for tools
 * installed since Code Hangar started.
 *
 * It lives in the header every project tab shares, so it is never more than one press away. Each
 * project keeps its own list; nothing here starts anything by itself.
 */
export function ProjectCliShortcut({
  available,
  state,
  busy,
  onOpen,
  onManage
}: {
  available: boolean;
  state: CliShortcutState | null;
  busy: boolean;
  onOpen: (toolId?: string | null) => void;
  onManage: () => void;
}) {
  const [menuOpen, setMenuOpen] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  // The app's own menus close on Escape and on a press anywhere else.
  useEffect(() => {
    if (!menuOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!containerRef.current?.contains(event.target as Node)) setMenuOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setMenuOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [menuOpen]);

  if (!available) return null;
  const primary = cliShortcutPrimary(state);
  const others = cliShortcutOthers(state);
  const help = cliShortcutHelp(primary?.label ?? null);

  // With nothing to open there is no "open" button at all: the one control is the way to add a
  // tool, so nothing can be pressed that would have nothing to start.
  if (!primary) {
    return (
      <div className="project-cli-shortcut" ref={containerRef} data-help={help}>
        <button
          className="toolbar-button project-cli-main"
          type="button"
          disabled={busy}
          data-help={help}
          onClick={onManage}
        >
          <TerminalSquare size={15} />
          {CLI_SHORTCUT_COPY.addFirst}
        </button>
      </div>
    );
  }

  return (
    <div className="project-cli-shortcut" ref={containerRef} data-help={help}>
      <button
        className="toolbar-button project-cli-main"
        type="button"
        disabled={!cliShortcutCanOpen(state, available, busy)}
        data-help={help}
        onClick={() => onOpen(primary.id)}
      >
        <TerminalSquare size={15} />
        {cliShortcutButtonLabel(state)}
      </button>
      <button
        className="icon-button project-cli-caret"
        type="button"
        aria-expanded={menuOpen}
        aria-haspopup="menu"
        aria-label={CLI_SHORTCUT_COPY.more}
        disabled={busy}
        data-help="The other tools this project opens, and where to change them."
        onClick={() => setMenuOpen((open) => !open)}
      >
        <ChevronDown size={16} />
      </button>
      {menuOpen ? (
        <div className="project-cli-menu" role="menu" aria-label={CLI_SHORTCUT_COPY.more}>
          {others.length > 0 ? (
            <span className="project-cli-menu-title">{CLI_SHORTCUT_COPY.chosenTitle}</span>
          ) : null}
          {others.map((option) => (
            <button
              key={option.id}
              role="menuitem"
              type="button"
              className="project-cli-menu-item"
              disabled={busy}
              data-help={cliShortcutHelp(option.label)}
              onClick={() => {
                setMenuOpen(false);
                onOpen(option.id);
              }}
            >
              <TerminalSquare size={14} />
              Open {cliToolOptionLabel(option)}
            </button>
          ))}
          <button
            role="menuitem"
            type="button"
            className="project-cli-menu-item"
            onClick={() => {
              setMenuOpen(false);
              onManage();
            }}
          >
            {CLI_SHORTCUT_COPY.manage}
          </button>
        </div>
      ) : null}
    </div>
  );
}
