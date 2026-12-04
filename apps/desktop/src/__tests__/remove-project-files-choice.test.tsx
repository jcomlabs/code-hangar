// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { projectRemovalFilesAction } from "../removeProjectDialog";
import type { ProjectSummary } from "../types";
import { RemoveProjectDialog, RemoveProjectFilesChoice, removeProjectFilesWarning } from "../views/RemoveProjectDialog";

const noop = () => undefined;
const withApp: ProjectSummary = {
  id: 17, name: "Payments API", path: "C:\\Projects\\Payments API", source: "scan", contextCount: 1,
  pinned: false, scanState: "scanned", app: "cursor", apps: ["cursor"]
};
const noApp: ProjectSummary = { id: 18, name: "Loose", path: "C:\\Projects\\Loose", source: "scan", contextCount: 0, pinned: false, scanState: "scanned" };
const dialogSource = readFileSync(new URL("../views/RemoveProjectDialog.tsx", import.meta.url), "utf8");

describe("Remove… › Also remove its files (Screen 10)", () => {
  it("offers Move or Delete, each with what happens next and hover help", () => {
    const move = renderToStaticMarkup(createElement(RemoveProjectFilesChoice, { value: "move", onChange: noop }));
    expect(move).toContain("<legend>What happens to its files</legend>");
    expect(move).toContain("<strong>Move them to a recovery folder</strong>");
    expect(move).toContain("<strong>Delete them…</strong>");
    expect(move).toContain("with a backup, to the Recycle Bin, or permanently. Private files stay unless you tick them; shared files always stay.");
    expect(move).toMatch(/checked="" value="move"/);
    expect(move).not.toMatch(/checked="" value="delete"/);
    for (const label of move.match(/<label\b[^>]*>/g) ?? []) expect(label).toMatch(/data-help="[^"]{20,}"/);

    const del = renderToStaticMarkup(createElement(RemoveProjectFilesChoice, { value: "delete", onChange: noop }));
    expect(del).toMatch(/checked="" value="delete"/);
    expect(del).not.toMatch(/checked="" value="move"/);
  });

  it("says the lists wait until all its files are gone and its folder is empty, for both choices", () => {
    expect(removeProjectFilesWarning("Payments API", "delete")).toBe(
      "checks the project and asks how to delete its files: back up then delete, send them to the Recycle Bin, or delete them permanently. Payments API is removed from the lists you chose only after all its files are gone and its folder is empty. If some stay, it stays listed."
    );
    expect(removeProjectFilesWarning("Payments API", "move")).toBe(
      "checks the project. You back it up, then confirm moving its files to a recovery folder. Payments API is removed from the lists you chose only after all its files are gone and its folder is empty. If some stay, it stays listed."
    );
  });

  it("sends the files choice only when the files are removed, and Move when none was made", () => {
    expect(projectRemovalFilesAction({ fromDisk: false, filesAction: "delete" })).toBeNull();
    expect(projectRemovalFilesAction({ fromDisk: true })).toBe("move");
    expect(projectRemovalFilesAction({ fromDisk: true, filesAction: "move" })).toBe("move");
    expect(projectRemovalFilesAction({ fromDisk: true, filesAction: "delete" })).toBe("delete");
    expect(dialogSource).toContain("...(fromDisk ? { filesAction } : {}),");
  });

  it("clears the ticks and the typed name when the files choice changes", () => {
    const handler = dialogSource.slice(dialogSource.indexOf("const chooseFilesAction ="), dialogSource.indexOf("return (", dialogSource.indexOf("const chooseFilesAction =")));
    expect(handler).toContain("setFilesAction(next);");
    expect(handler).toContain("setAcknowledged(false);");
    expect(handler).toContain("setTypedProjectName(\"\");");
    expect(dialogSource).toContain("to confirm you want to {deletingFiles ? \"delete\" : \"move\"} its files");
  });

  it("the dialog itself says it moves and deletes nothing", () => {
    const html = renderToStaticMarkup(createElement(RemoveProjectDialog, { project: withApp, onCancel: noop, onConfirm: noop }));
    expect(html).toContain("<strong>Also remove its files</strong>");
    expect(html).toContain("Move them to a recovery folder, or delete them. You choose and confirm in Review &amp; clean.");
    expect(html).toContain("This dialog doesn&#x27;t change any files.");
    expect(html).not.toContain("deleting permanently is a separate choice in Recovery");
    expect(html).not.toContain("Also move its files to a recovery folder");
  });
});

describe("Remove… optional advice slot", () => {
  const slotBlock = /<div class="remove-project-second-opinion">[\s\S]*?<\/p><\/div>/u;
  const render = (project: ProjectSummary, secondOpinion?: unknown) => renderToStaticMarkup(createElement(RemoveProjectDialog, {
    project,
    onCancel: noop,
    onConfirm: noop,
    ...(secondOpinion === undefined ? {} : { secondOpinion: secondOpinion as never })
  }));

  it("shows the slot under Remove from AI apps while it is ticked, only when the host passes something", () => {
    const html = render(withApp, createElement("p", { className: "slot-probe" }, "Advice from the host"));
    expect(html).toContain('<div class="remove-project-second-opinion"><p class="slot-probe">Advice from the host</p></div>');
    expect(html.indexOf("remove-project-second-opinion")).toBeGreaterThan(html.indexOf("Remove from AI apps"));
    expect(html.indexOf("remove-project-second-opinion")).toBeLessThan(html.indexOf("<strong>Remove from Code Hangar</strong>"));
    for (const empty of [undefined, null, false, true, ""]) expect(render(withApp, empty)).not.toContain("remove-project-second-opinion");
    // No AI app lists it, so Remove from AI apps starts unticked and the slot stays away.
    expect(render(noApp, createElement("p", null, "Advice"))).not.toContain("remove-project-second-opinion");
  });

  it("never changes a tick, the button or its reason", () => {
    const without = render(withApp);
    const withSlot = render(withApp, createElement("p", { className: "slot-probe" }, "Keep it listed"));
    expect(withSlot.replace(slotBlock, "")).toBe(without);
  });

  it("names no AI source in the dialog itself", () => {
    for (const word of ["Second opinion", "Jev", "decision_provider", "DecisionProvider", "General AI"]) expect(dialogSource).not.toContain(word);
  });
});
