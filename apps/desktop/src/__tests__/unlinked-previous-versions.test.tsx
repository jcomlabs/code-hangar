// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import ts from "typescript";

import { api } from "../api";
import type { UnlinkedPreviousVersion } from "../types";
import {
  UNLINKED_VERSIONS_CARD_HELP,
  UNLINKED_VERSIONS_INTRO,
  UNLINKED_VERSIONS_TITLE,
  UnlinkedPreviousVersions,
  UnlinkedPreviousVersionsPanel,
  unlinkedVersionConfirmText,
  unlinkedVersionReasonText
} from "../views/UnlinkedPreviousVersions";

const apiSource = readFileSync(new URL("../api.ts", import.meta.url), "utf8") as string;
const recovery = readFileSync(new URL("../views/RecoveryView.tsx", import.meta.url), "utf8") as string;
const panel = readFileSync(new URL("../views/UnlinkedPreviousVersions.tsx", import.meta.url), "utf8") as string;
const mainRs = readFileSync(new URL("../../src-tauri/src/main.rs", import.meta.url), "utf8") as string;
const editSnapshotRs = readFileSync(new URL("../../../../crates/hangar-api/src/edit_snapshot.rs", import.meta.url), "utf8") as string;

function version(overrides: Partial<UnlinkedPreviousVersion>): UnlinkedPreviousVersion {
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

function panelHtml(
  versions: UnlinkedPreviousVersion[],
  options: { confirmId?: number | null; busyId?: number | null; deleteOffReason?: string | null; advancedMode?: boolean } = {}
) {
  return renderToStaticMarkup(createElement(UnlinkedPreviousVersionsPanel, {
    versions,
    confirmId: options.confirmId ?? null,
    busyId: options.busyId ?? null,
    message: null,
    deleteOffReason: options.deleteOffReason ?? null,
    advancedMode: options.advancedMode ?? false,
    onAskDelete: () => undefined,
    onCancelDelete: () => undefined,
    onDelete: () => undefined
  }));
}

function buttonHelps(html: string) {
  return (html.match(/<button\b[^>]*>/g) ?? []).map((tag) => /data-help="([^"]*)"/.exec(tag)?.[1] ?? "");
}

describe("Recovery › Previous versions not linked to a file: what the list says", () => {
  it("says why each version isn't linked, and whether it can still come back by itself", () => {
    expect(unlinkedVersionReasonText("fileNotFound")).toContain("The file was moved, renamed or deleted, so this version can't link to it.");
    expect(unlinkedVersionReasonText("projectNotListed")).toContain("Add the project again and this version links to its file");
    expect(UNLINKED_VERSIONS_INTRO).toContain("Each one links to its file again by itself once the file is back there.");
    for (const text of [UNLINKED_VERSIONS_INTRO, UNLINKED_VERSIONS_CARD_HELP, unlinkedVersionReasonText("fileNotFound"), unlinkedVersionReasonText("projectNotListed")]) {
      expect(text).not.toMatch(/orphan|snapshot|inventory|catalog|database|metadata|\bindex\b/i);
    }
  });

  it("promises only what the delete does: Code Hangar's own saved copy, never a project file", () => {
    expect(UNLINKED_VERSIONS_INTRO).toContain("Delete removes only Code Hangar's saved copy, never a project file.");
    for (const reason of ["fileNotFound", "projectNotListed"]) {
      const text = unlinkedVersionConfirmText(reason);
      expect(text).toContain("deletes its saved copy of this version for good");
      expect(text).toContain("Your project files aren't touched.");
    }
    // A version whose project isn't back could still have come back: say it won't.
    expect(unlinkedVersionConfirmText("projectNotListed")).toContain("If you add the project back later, this version won't come back.");
    expect(unlinkedVersionConfirmText("fileNotFound")).not.toContain("won't come back");
  });

  it("lists each version with its place, when it was saved, its size and a Delete that asks first", () => {
    const html = panelHtml([
      version({ id: 41 }),
      version({ id: 42, path: "D:\\Old\\tool\\config.json", origin: "value", reason: "projectNotListed", bytes: 512 })
    ]);
    expect(html).toContain(UNLINKED_VERSIONS_TITLE);
    expect(html).toContain("C:\\Work\\App\\notes.md");
    expect(html).toContain("D:\\Old\\tool\\config.json");
    expect(html).toContain("Before a text edit · saved ");
    expect(html).toContain("Before a value change · saved ");
    expect(html).toContain("2 versions · about 2.5 KB of saved copies");
    expect(html).toContain("<small>2.0 KB</small>");
    expect(html).toContain("<small>512 B</small>");
    expect(html.match(/>Delete…<\/button>/g)).toHaveLength(2);
    expect(html).not.toContain("Delete this version");
    // Ids only in Detailed view.
    expect(html).not.toContain("version #41");
    expect(panelHtml([version({ id: 41 })], { advancedMode: true })).toContain("version #41");
    for (const help of buttonHelps(html)) expect(help.length).toBeGreaterThanOrEqual(20);
    const cardHelp = /class="activity-card unlinked-versions-card"[^>]*data-help="([^"]*)"/.exec(html)?.[1] ?? "";
    expect(cardHelp.length).toBeGreaterThanOrEqual(20);
  });

  it("asks once before deleting, and the other Delete buttons wait meanwhile", () => {
    const asking = panelHtml([version({ id: 41 }), version({ id: 42, reason: "projectNotListed" })], { confirmId: 42 });
    expect(asking).toContain("Code Hangar deletes its saved copy of this version for good. Your project files aren&#x27;t touched. If you add the project back later, this version won&#x27;t come back.");
    expect(asking).toContain(">Keep it</button>");
    const confirmButton = /<button[^>]*class="danger-button"[^>]*>/.exec(asking)?.[0] ?? "";
    expect(confirmButton).not.toBe("");
    expect(confirmButton).not.toContain("disabled=\"\"");
    expect(asking).toContain("Delete this version</button>");
    // Only one confirmation at a time: the other row's Delete… waits.
    expect(asking.match(/<button[^>]*disabled=""[^>]*>Delete…<\/button>/g)).toHaveLength(1);
    for (const help of buttonHelps(asking)) expect(help.length).toBeGreaterThanOrEqual(20);

    const deleting = panelHtml([version({ id: 41 })], { confirmId: 41, busyId: 41 });
    expect(deleting).toContain("Deleting…");
    expect(deleting).toMatch(/<button[^>]*disabled=""[^>]*>Keep it<\/button>/);
  });

  it("keeps Delete off, with the reason on hover, while another file action runs", () => {
    const reason = "Wait for the current file action to finish.";
    const html = panelHtml([version({ id: 41 })], { deleteOffReason: reason });
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*data-help="Wait for the current file action to finish\."[^>]*>Delete…<\/button>/);
    const asking = panelHtml([version({ id: 41 })], { confirmId: 41, deleteOffReason: reason });
    expect(/<button[^>]*class="danger-button"[^>]*>/.exec(asking)?.[0]).toContain("disabled=\"\"");
  });

  it("shows nothing until the backend lists a version", () => {
    expect(renderToStaticMarkup(createElement(UnlinkedPreviousVersions, {}))).toBe("");
  });
});

describe("the latest saved-versions read owns the list and its empty state", () => {
  function reader(load: () => Promise<UnlinkedPreviousVersion[]>) {
    const start = panel.indexOf("const load = useCallback(");
    const end = panel.indexOf("\n  }, [", start);
    const { outputText } = ts.transpileModule(panel.slice(start, end) + "\n  }, []);", {
      compilerOptions: { target: ts.ScriptTarget.ES2022 }
    });
    const count = vi.fn();
    const versions = vi.fn();
    const error = vi.fn();
    const scope = { api: { unlinkedPreviousVersions: load }, readSequence: { current: 0 }, mounted: { current: true },
      setVersions: versions, setLoadError: error, refreshKey: "inventory", onCountChange: count, useCallback: (callback: unknown) => callback };
    const refresh = new Function(...Object.keys(scope), outputText + "\nreturn load;")(...Object.values(scope)) as () => Promise<void>;
    return { refresh, count, versions, error };
  }

  it("waits for the latest result before announcing an empty list", async () => {
    let finish!: (rows: UnlinkedPreviousVersion[]) => void;
    const first = new Promise<UnlinkedPreviousVersion[]>((resolve) => { finish = resolve; });
    const listed = [version({ id: 41 })];
    const h = reader(vi.fn().mockReturnValueOnce(first).mockResolvedValueOnce(listed));
    const older = h.refresh();
    expect(h.count).toHaveBeenLastCalledWith({ key: "inventory", count: null });
    await h.refresh();
    finish([]);
    await older;
    expect(h.versions).toHaveBeenCalledExactlyOnceWith(listed);
    expect(h.count).toHaveBeenLastCalledWith({ key: "inventory", count: 1 });
  });

  it("distinguishes an unread inventory from a confirmed empty retry", async () => {
    const h = reader(vi.fn().mockRejectedValueOnce(new Error("fixture read failure")).mockResolvedValueOnce([]));
    await h.refresh();
    expect(h.count).toHaveBeenLastCalledWith({ key: "inventory", count: null });
    expect(h.versions).not.toHaveBeenCalled();
    expect(h.error).toHaveBeenLastCalledWith(expect.stringContaining("Couldn't list"));
    expect(h.error.mock.lastCall?.[0]).not.toContain("still kept");
    await h.refresh();
    expect(h.count).toHaveBeenLastCalledWith({ key: "inventory", count: 0 });
    expect(h.error).toHaveBeenLastCalledWith(null);
  });
});

describe("Recovery › Previous versions not linked to a file: the contract with the backend", () => {
  it("uses two commands that exist only where file actions exist", () => {
    expect(apiSource).toContain('optionalCommand<UnlinkedPreviousVersion[]>("edit_snapshots_unlinked", undefined, () => fixtureApi.unlinkedPreviousVersions())');
    expect(apiSource).toContain('optionalCommand<UnlinkedPreviousVersionDeleted>("edit_snapshot_delete_unlinked", { snapshotId }, () => fixtureApi.deleteUnlinkedPreviousVersion(snapshotId))');
    for (const command of ["edit_snapshots_unlinked", "edit_snapshot_delete_unlinked"]) {
      expect(mainRs).toMatch(new RegExp(`#\\[cfg\\(feature = "mutation"\\)\\]\\n#\\[tauri::command\\]\\nasync fn ${command}\\(`));
      // The Local and AI Connector handler lists; the read-only base has no previous versions.
      expect(mainRs.match(new RegExp(`^\\s+${command},$`, "gm"))).toHaveLength(2);
    }
  });

  it("deletes only an unlinked version's own saved copy, inside edit-snapshots, after the same waits as other file actions", () => {
    const deleteFn = editSnapshotRs.slice(editSnapshotRs.indexOf("fn delete_unlinked_with_conn("), editSnapshotRs.indexOf("fn same_canonical_file("));
    expect(deleteFn.length).toBeGreaterThan(0);
    expect(deleteFn).toContain("if node_id != START_OVER_UNLINKED_ID");
    expect(deleteFn).toContain("snapshot_destination_is_owned(snapshot_root, &destination)");
    expect(deleteFn).toContain("is_plain_folder(&metadata)");
    expect(deleteFn).toContain("TransactionBehavior::Immediate");
    const guard = editSnapshotRs.slice(editSnapshotRs.indexOf("pub(crate) fn delete_unlinked("), editSnapshotRs.indexOf("fn edit_snapshot_table_exists("));
    expect(guard).toContain("state.jobs.has_any_running_job()");
    expect(guard).toContain("inventory_mutation_gate.try_write()");
    expect(guard).toContain("ensure_not_waiting_to_start_over(state)");
  });

  it("sits on the Recovery page and keeps Recovery from calling itself empty while versions wait", () => {
    expect(recovery).toContain("<UnlinkedPreviousVersions");
    expect(recovery).toContain("onCountChange={setUnlinkedInventory}");
    expect(recovery).toContain("&& unlinkedVersionCount === 0");
    expect(recovery.indexOf("<UnlinkedPreviousVersions")).toBeLessThan(recovery.indexOf("{showFinalCleanup ? ("));
    expect(panel).not.toContain("dangerouslySetInnerHTML");
  });

  it("the browser demo has no previous versions, and its delete changes nothing", async () => {
    expect(await api.unlinkedPreviousVersions()).toEqual([]);
    await expect(api.deleteUnlinkedPreviousVersion(1)).rejects.toThrow("Nothing changed.");
  });
});
