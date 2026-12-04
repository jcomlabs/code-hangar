// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { KeptNote, UnlinkedPreviousVersion } from "../types";
import { KEPT_NOTES_DELETE_OPEN_HELP, KeptNotesPanel, type KeptNotesConfirm } from "../views/KeptNotesCard";
import { UNLINKED_VERSIONS_DELETE_OPEN_HELP, UnlinkedPreviousVersionsPanel } from "../views/UnlinkedPreviousVersions";

// Accessibility and layout guards from the global review of the copy pass:
// dialogs that stay inside the window, a project name that never shrinks to
// nothing, a stopped move that never looks finished, and button names that
// start with the words on the button (WCAG 2.5.3, label in name).

const styles = readFileSync(new URL("../styles.css", import.meta.url), "utf8") as string;
const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8") as string;
const review = readFileSync(new URL("../views/ReviewImpactView.tsx", import.meta.url), "utf8") as string;
const discover = readFileSync(new URL("../views/DiscoverView.tsx", import.meta.url), "utf8") as string;
const keptSource = readFileSync(new URL("../views/KeptNotesCard.tsx", import.meta.url), "utf8") as string;
const unlinkedSource = readFileSync(new URL("../views/UnlinkedPreviousVersions.tsx", import.meta.url), "utf8") as string;

/** Every declaration block whose selector list is exactly `selector`. */
function rulesFor(selector: string): string[] {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return [...styles.matchAll(new RegExp(`(?:^|\\n)${escaped}\\s*\\{([^}]*)\\}`, "g"))].map((match) => match[1]);
}

describe("dialogs stay inside the window", () => {
  it("bounds the Remove… and Start over dialogs like Add projects, and pins their buttons", () => {
    // The backdrop starts every dialog 88px down; 112px leaves 24px under it.
    expect(styles).toMatch(/\.dialog-backdrop \{[^}]*padding-top: 88px;/);
    const bounded = rulesFor(".command-dialog.reset-all-dialog").join("\n");
    expect(bounded).toContain("max-height: calc(100vh - 112px);");
    expect(bounded).toContain("overflow-y: auto;");
    const startOver = rulesFor(".start-over-dialog").join("\n");
    expect(startOver).toContain("max-height: calc(100vh - 112px);");
    expect(startOver).not.toContain("100vh - 42px");
    const actions = rulesFor(".reset-all-dialog > .reset-all-actions").join("\n");
    expect(actions).toContain("position: sticky;");
    expect(actions).toContain("bottom: -12px;");
    expect(actions).toContain("background: inherit;");
  });
});

describe("sidebar project rows", () => {
  it("lets scan-state pills show their words and gives the name a minimum width", () => {
    expect(rulesFor(".project-status-pill").join("\n")).toContain("max-width: 92px;");
    // Scan-state pills may grow to 150px; the name's 72px floor still wins first.
    expect(rulesFor(".project-status-pill[class*=\"watch-\"]").join("\n")).toContain("max-width: 150px;");
    for (const match of styles.matchAll(/\.project-status-pill[^{,]*\{([^}]*)\}/g)) {
      const width = /max-width:\s*(\d+)px/.exec(match[1]);
      if (width) expect(Number(width[1])).toBeLessThanOrEqual(150);
    }
    const rows = rulesFor(".project-row").map((body) => /grid-template-columns:\s*([^;]+);/.exec(body)?.[1]).filter(Boolean);
    expect(rows[rows.length - 1]).toBe("22px minmax(72px, 1fr) minmax(0, auto)");
    // Design pass: in the app the pill sits under the name, so the name keeps the
    // full width and a scan-state pill shows all its words.
    expect(styles).toContain(".app-shell .project-row {\n  grid-template-columns: 22px minmax(0, 1fr);");
    expect(styles).toContain(".app-shell .project-row .project-status-slot {\n  grid-column: 2;\n  grid-row: 2;");
    expect(styles).toContain(".app-shell .project-status-pill[class*=\"watch-\"] {\n  max-width: none;");
    // The words cut off by "…" stay available on hover and to screen readers.
    expect(app).toContain("<span className={`project-status-pill watch-${watchBadge}`} title={projectWatchLabel(watchBadge)}>{projectWatchLabel(watchBadge)}</span>");
  });
});

describe("a stopped move never looks finished", () => {
  it("uses the grey note colours in every theme, OLED included, and a warning icon", () => {
    expect(styles).toMatch(/\.app-shell\[data-theme="oled"\] \.mutation-completion\.stopped[^{]*\{[^}]*background: var\(--inline-note-bg\);/);
    expect(review).toContain("{moveOutcome.stopped ? <AlertTriangle size={18} aria-hidden=\"true\" /> : <CheckCircle2 size={18} aria-hidden=\"true\" />}");
  });
});

describe("button names start with the words on the button", () => {
  it("names the status-bar Show and Undo removal buttons", () => {
    // Keep the aria-label after onClick: flow-followups-b pins that source prefix.
    expect(app).toContain("<button type=\"button\" onClick={showOutOfDateProjects} aria-label=\"Show projects out of date or missing\"");
    expect(app).toContain("aria-label={`Undo removal of ${appRemovalUndo.name}`}");
  });

  it("names each Find projects suggestion button after its folder", () => {
    expect(discover).toContain("aria-label={`Added · Open ${candidate.displayName}`}");
    expect(discover).toContain("aria-label={`${blocksAdd ? \"Already covered\" : \"Add to Code Hangar\"}: ${candidate.displayName}`}");
  });
});

function keptNote(overrides: Partial<KeptNote>): KeptNote {
  return {
    kind: "comment",
    id: 1,
    folderKey: "c:/work/app",
    folder: "C:\\Work\\App",
    itemPath: "README.md",
    preview: "Rewrite the intro",
    truncated: false,
    lineStart: null,
    lineEnd: null,
    createdAt: "2026-09-20T10:00:00Z",
    keptAt: "2026-09-21T10:00:00Z",
    reason: "folderNotAdded",
    ...overrides
  };
}

function keptHtml(notes: KeptNote[], confirm: KeptNotesConfirm) {
  return renderToStaticMarkup(createElement(KeptNotesPanel, {
    notes,
    confirm,
    acknowledged: false,
    busy: false,
    message: null,
    onAskDelete: () => undefined,
    onCancelDelete: () => undefined,
    onAcknowledge: () => undefined,
    onDelete: () => undefined
  }));
}

function unlinkedVersion(overrides: Partial<UnlinkedPreviousVersion>): UnlinkedPreviousVersion {
  return {
    id: 41,
    path: "C:\\Work\\App\\notes.md",
    createdAt: "2026-09-20T10:00:00Z",
    bytes: 2048,
    origin: "manual",
    reason: "fileNotFound",
    ...overrides
  };
}

describe("comment boxes have a name a screen reader can read", () => {
  it("names the add box and the edit box; a placeholder alone is not a name", () => {
    const comments = readFileSync(new URL("../views/CommentsPanel.tsx", import.meta.url), "utf8") as string;
    const boxes = [...comments.matchAll(/<textarea\b[^]*?\n\s*\/>/g)].map((match) => match[0]);
    expect(boxes).toHaveLength(2);
    expect(boxes[0]).toContain('aria-label="Edit your comment"');
    expect(boxes[1]).toContain('aria-label={scope === "project" ? "Add a project comment" : "Add a comment"}');
  });
});

describe("count-ups inside live regions announce only the final value (UI-6)", () => {
  it("reads the Review delete result's freed space once, not every frame", () => {
    expect(review).toContain("<CountUp value={deleteOutcome.freedBytes} startFrom={0} format={formatBytes} announceFinal />");
  });

  it("keeps the scan celebration out of screen readers; the status bar and a moment already announce it", () => {
    const start = app.indexOf('className="scan-celebration"');
    expect(start).toBeGreaterThan(-1);
    const openingTag = app.slice(start, app.indexOf(">", start));
    expect(openingTag).toContain('aria-hidden="true"');
    expect(openingTag).not.toContain('role="status"');
  });
});

describe("inline delete confirmations and keyboard focus", () => {
  it("names each kept note's Delete… button and says why the others are off", () => {
    const notes = [
      keptNote({ id: 1, itemPath: "README.md" }),
      keptNote({ id: 2, kind: "codeNote", itemPath: "src/main.rs", lineStart: 3, lineEnd: 3 })
    ];
    const idle = keptHtml(notes, null);
    expect(idle).toContain('aria-label="Delete… Comment on README.md"');
    expect(idle).toContain('aria-label="Delete… Note on src/main.rs, line 3"');
    expect(idle).toContain('aria-label="Delete all 2 notes… from C:\\Work\\App"');
    expect(idle).not.toContain(KEPT_NOTES_DELETE_OPEN_HELP);
    const asking = keptHtml(notes, { scope: "note", kind: "comment", id: 1 });
    // The other note's Delete… and the folder's Delete all are off, and say why.
    expect(asking.match(new RegExp(`<button[^>]*disabled=""[^>]*data-help="${KEPT_NOTES_DELETE_OPEN_HELP.replace("'", "&#x27;")}"`, "g"))).toHaveLength(2);
  });

  it("says why the other unlinked versions' Delete… buttons are off while one asks", () => {
    const html = renderToStaticMarkup(createElement(UnlinkedPreviousVersionsPanel, {
      versions: [unlinkedVersion({ id: 41 }), unlinkedVersion({ id: 42, path: "C:\\Work\\App\\plan.md" })],
      confirmId: 41,
      busyId: null,
      message: null,
      onAskDelete: () => undefined,
      onCancelDelete: () => undefined,
      onDelete: () => undefined
    }));
    expect(html).toMatch(new RegExp(`<button[^>]*aria-label="Delete the previous version of plan\\.md…"[^>]*disabled=""[^>]*data-help="${UNLINKED_VERSIONS_DELETE_OPEN_HELP.replace("'", "&#x27;")}"`));
  });

  it("moves focus into a confirmation, back to its Delete… button on cancel, and to the result after a delete", () => {
    // Opening: the first control of the confirmation takes focus when it mounts.
    expect(keptSource).toContain('<input type="checkbox" autoFocus checked={acknowledged}');
    expect(unlinkedSource).toContain('<button type="button" className="secondary-button" autoFocus disabled={busy} onClick={keepIt}');
    // Cancel / Keep it: focus goes back to the button that opened the confirmation.
    expect(keptSource).toContain("onClick={cancelDelete}");
    expect(keptSource).toContain("if (trigger && trigger.isConnected && !trigger.disabled) trigger.focus();");
    expect(unlinkedSource).toContain("if (trigger && trigger.isConnected && !trigger.disabled) trigger.focus();");
    // After a delete the row is gone: focus the result message, which can take focus.
    expect(keptSource).toContain("else messageRef.current?.focus();");
    expect(unlinkedSource).toContain("else messageRef.current?.focus();");
    expect(keptSource).toContain('<p ref={messageRef} className="kept-notes-result" role="status" tabIndex={-1}>');
    expect(unlinkedSource).toContain('<p ref={messageRef} className="unlinked-versions-result" role="status" tabIndex={-1}>');
    // The last one deleted: the list is gone too, so the lone result message takes focus.
    expect(keptSource).toContain('<p ref={focusLostResult} className="kept-notes-result" role="status" tabIndex={-1}>');
    expect(unlinkedSource).toContain('<p ref={focusLostResult} className="unlinked-versions-result" role="status" tabIndex={-1}>');
  });

  // UI-7: every other inline confirmation uses the shared hook. Each one opens on
  // a safe control (autoFocus), cancels through one function that marks the
  // cancel (so focus goes back to its opener), and closes on Escape.
  const confirmSources: Record<string, string> = Object.fromEntries([
    "views/ProjectVersionsCard.tsx",
    "views/ViewerVersionsCard.tsx",
    "views/CommentsPanel.tsx",
    "views/AiLearningTools.tsx",
    "views/project-center/ValueEditor.tsx",
    "views/project-center/PreviousVersions.tsx",
    "views/project-center/CorrectionChecks.tsx",
    "views/AiAssist.tsx",
    "views/SettingsView.tsx"
  ].map((path) => [path, readFileSync(new URL(`../${path}`, import.meta.url), "utf8") as string]));

  it("gives every other inline confirmation a defined focus on open, Cancel, Escape and after it is done", () => {
    for (const [path, source] of Object.entries(confirmSources)) {
      expect(source, path).toContain("useInlineConfirmFocus(");
      expect(source, path).toMatch(/\.?markCancelled\(\);/);
      expect(source, path).toMatch(/onKeyDown=\{(?:\w+\.)?onConfirmKeyDown\(/);
      expect(source, path).toMatch(/ref=\{(?:\w+\.)?triggerRef\(/);
      expect(source, path).toContain("autoFocus");
    }
    // Rows that disappear after a delete: the neighbours are captured first.
    for (const path of ["views/CommentsPanel.tsx", "views/AiLearningTools.tsx", "views/project-center/ValueEditor.tsx", "views/SettingsView.tsx"]) {
      expect(confirmSources[path], path).toMatch(/rememberNeighbours\(/);
    }
    // CorrectionChecks's three confirmations can be open at once: one hook each.
    expect(confirmSources["views/project-center/CorrectionChecks.tsx"].match(/useInlineConfirmFocus\(/g)).toHaveLength(3);
  });

  it("treats Cancel in the second Undo AI change question as a cancel (16v finding 3)", () => {
    const previous = confirmSources["views/project-center/PreviousVersions.tsx"];
    const cancelled = previous.indexOf("if (undone === false) undoConfirm.markCancelled();");
    expect(cancelled).toBeGreaterThan(-1);
    expect(previous.indexOf("setConfirmSessionId(null);", cancelled)).toBeGreaterThan(cancelled);
    expect(previous.slice(cancelled, previous.indexOf("setConfirmSessionId(null);", cancelled))).not.toContain("await");
  });

  it("focuses a version card's lone result only after a delete, never a failed first count (16v finding 8)", () => {
    for (const path of ["views/ProjectVersionsCard.tsx", "views/ViewerVersionsCard.tsx"]) {
      const source = confirmSources[path];
      expect(source, path).toContain('<p ref={focusLoneResult} className="muted" role="status" tabIndex={-1}>');
      expect(source, path).toContain("if (!node || !deletedRef.current) return;");
      expect(source.match(/deletedRef\.current = true;/g), path).toHaveLength(1);
      expect(source, path).not.toContain("ref={focusIfFocusLost}");
    }
  });

  it("never puts focus on an option or consent checkbox in the AI request approve form", () => {
    const settings = confirmSources["views/SettingsView.tsx"];
    const start = settings.indexOf('<div className="request-approve"');
    const end = settings.indexOf("</div>\n              ) : (", start);
    expect(start).toBeGreaterThan(-1);
    expect(end).toBeGreaterThan(start);
    const form = settings.slice(start, end);
    expect(form).not.toMatch(/<input[^>]*autoFocus/);
    expect(form.match(/autoFocus/g)).toHaveLength(1);
    expect(form).toMatch(/autoFocus disabled=\{busy\} onClick=\{cancelApproveForm\}/);
  });

  it("opens each acknowledgement checkbox, not the destructive button, and never uses alertdialog in views", () => {
    for (const path of ["views/CommentsPanel.tsx", "views/AiLearningTools.tsx", "views/project-center/CorrectionChecks.tsx"]) {
      expect(confirmSources[path], path).toMatch(/<input type="checkbox" autoFocus checked=/);
    }
    expect(confirmSources["views/project-center/ValueEditor.tsx"]).toContain('<button type="button" autoFocus data-help="Keep your earlier text here so you can still copy it." onClick={keepOldText}>Keep it</button>');
    for (const source of Object.values(confirmSources)) {
      expect(source).not.toMatch(/className="danger-button[^"]*"[^>]*autoFocus/);
    }
    // useNativeCloseGuard's focusOpenQuestion still selects [role="alertdialog"] for
    // the close question; inline confirmations are groups, so they never match it.
    const viewFiles = (dir: URL, prefix = ""): string[] => (readdirSync(dir) as string[]).flatMap((name) => {
      const entry = new URL(name, dir);
      if ((statSync(entry) as { isDirectory(): boolean }).isDirectory()) return viewFiles(new URL(`${name}/`, dir), `${prefix}${name}/`);
      return name.endsWith(".tsx") ? [`${prefix}${name}`] : [];
    });
    const views = viewFiles(new URL("../views/", import.meta.url));
    expect(views.length).toBeGreaterThan(20);
    for (const path of views) {
      expect(readFileSync(new URL(`../views/${path}`, import.meta.url), "utf8") as string, path).not.toContain('role="alertdialog"');
    }
  });
});

/** Every rule of the stylesheet as [selector list, declarations], comments removed. */
function allRules(source: string): [string, string][] {
  const found: [string, string][] = [];
  const pattern = /([^{}]+)\{([^{}]*)\}/g;
  const plain = source.replace(/\/\*[\s\S]*?\*\//g, "");
  for (let match = pattern.exec(plain); match; match = pattern.exec(plain)) {
    found.push([match[1].trim(), match[2]]);
  }
  return found;
}

describe("keyboard focus is visible on controls with no focus rule of their own", () => {
  const all = allRules(styles);
  const fallback = all.filter(([selector]) => selector.startsWith(":where(button") && selector.endsWith(":focus-visible"));

  it("has one fallback ring, in the accent colour, for buttons, links and summaries", () => {
    expect(fallback).toHaveLength(1);
    const [selector, declarations] = fallback[0];
    for (const control of ["button", "summary", "a[href]", '[role="button"]']) expect(selector).toContain(control);
    expect(declarations).toMatch(/outline:\s*2px solid var\(--accent\)/);
    expect(declarations).toMatch(/outline-offset:\s*1px/);
  });

  it("keeps the fallback at zero specificity, so a control's own focus style always wins", () => {
    // Everything that names an element or class sits inside :where(); what is
    // left outside is the pseudo-class alone.
    const [selector] = fallback[0];
    expect(selector.replace(/:where\([^)]*\)/, "")).toBe(":focus-visible");
  });

  it("is what the top bar's buttons rely on: nothing else takes their outline away", () => {
    // The live walk found these with a focus that could barely be seen. If a
    // later rule gives them `outline: 0` without a replacement, it is back.
    const removesOutline = all.filter(([selector, declarations]) =>
      selector.includes(".toolbar-button") && /outline:\s*(0|none)\b/.test(declarations));
    expect(removesOutline).toEqual([]);
  });

  it("dims a tab that can't open yet without taking it out of reach", () => {
    const unavailable = all.filter(([selector]) => selector === '.tool-subnav button[aria-disabled="true"]');
    expect(unavailable).toHaveLength(1);
    expect(unavailable[0][1]).toMatch(/opacity:\s*0\.5/);
    expect(unavailable[0][1]).not.toMatch(/pointer-events|display:\s*none|visibility/);
  });
});

describe("keyboard focus can be told from the selection, and the page can be reached", () => {
  const all = allRules(styles);

  it.each([".brand-flyout", ".topbar-nav", ".primary-nav", ".project-workspace-nav", ".tool-subnav"])(
    "%s shows a ring on its focused destination, selected or not",
    (nav) => {
      // The last rule that says anything about the outline of a focused
      // destination is the one the browser applies: it must be the ring. An
      // earlier rule takes the outline away and leaves only a background, which
      // on the selected destination changes nothing.
      const outlines = all.filter(([selector, declarations]) =>
        selector.split(",").some((part) => part.trim() === `${nav} button:focus-visible`) && /outline(-offset)?:/.test(declarations));
      expect(outlines.length).toBeGreaterThan(0);
      expect(outlines.at(-1)![1]).toMatch(/outline:\s*2px solid var\(--accent\)/);
    }
  );

  it("puts Skip to content first in the window, off screen until the keyboard reaches it", () => {
    const shell = app.indexOf('className="app-shell"');
    const skip = app.indexOf('className="skip-to-content"');
    const topbar = app.indexOf('<header className="topbar">');
    expect(shell).toBeGreaterThan(-1);
    expect(skip).toBeGreaterThan(shell);
    expect(topbar).toBeGreaterThan(skip);
    // Nothing that takes focus sits between the window's opening tag and the
    // button: the skip button itself is the first `<button` after it.
    expect(app.indexOf("<button", shell)).toBeLessThan(skip);
    expect(app.slice(app.indexOf("<button", shell), skip)).not.toContain(">");

    const resting = all.filter(([selector]) => selector === ".skip-to-content");
    const focused = all.filter(([selector]) => selector === ".skip-to-content:focus-visible");
    expect(resting).toHaveLength(1);
    expect(focused).toHaveLength(1);
    expect(resting[0][1]).toMatch(/top:\s*-\d+px/);
    expect(focused[0][1]).toMatch(/top:\s*\d+px/);
    // Hidden by position only: `display: none` would take it out of the Tab order.
    expect(resting[0][1]).not.toMatch(/display:\s*none|visibility:\s*hidden/);
  });
});
