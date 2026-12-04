// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import ts from "typescript";
import { afterEach, describe, expect, it, vi } from "vitest";

import { fixtureApi } from "../fixtures";
import type { ReviewDeleteDeps } from "../reviewDeleteFlow";
import type { DeleteCheck, OperationPlan, ProjectSummary, ReviewDeleteMode } from "../types";
import { DecisionProviderReview, describeJevRequest, secondOpinionEntries, secondOpinionPlace, type DecisionContext } from "../views/DecisionProviderReview";
import { DeleteFilesDialog } from "../views/DeleteFilesDialog";
import { FinalRemoveReviewDialog, finalRemoveReviewSelection } from "../views/FinalRemoveReviewDialog";
import { RemoveProjectDialog } from "../views/RemoveProjectDialog";
import { SECOND_OPINION_ONE_PROJECT, secondOpinionKey } from "../views/SecondOpinionSlot";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;
const app = read("../App.tsx");
const reviewSource = read("../views/DecisionProviderReview.tsx");
const slotSource = read("../views/SecondOpinionSlot.tsx");
const noop = () => undefined;

// Three answers the slot can show. Whatever it shows, the host's own controls stay the same.
const ANSWERS: Array<[string, ReactNode]> = [
  ["yes", createElement("p", { className: "slot-probe" }, "Jev: Yes, removing this looks supported (advice only)")],
  ["no", createElement("p", { className: "slot-probe" }, "Jev: No, keep it and look closer")],
  ["error", createElement("p", { className: "slot-probe" }, "Jev couldn't be reached. No other AI was asked.")]
];

describe("Second opinion in the four places: the host's controls never depend on the answer", () => {
  const plan = { planId: "preview-17-1", target: { nodeId: 17, kind: "project", displayName: "Payments API", path: "C:\\Projects\\Payments API" } } as unknown as OperationPlan;
  const never = () => new Promise<never>(() => undefined);
  const deps: ReviewDeleteDeps = { check: never, confirm: never, start: never, pickFolder: never, backupFolderCheck: never, issueBackupToken: never, backupStart: never };
  const check = (mode: ReviewDeleteMode): DeleteCheck => ({
    previewId: `preview-${mode}`, digest: `v2:${"a".repeat(64)}`, mode, expiresAt: "2099-01-01T00:00:00Z", needsBackup: mode === "backupThenDelete",
    ready: { files: 1240, folders: 86, bytes: 2_254_857_830, items: 1240 }, kept: [],
    drives: [{ drive: "C:", freedBytes: 2_254_857_830, recycleBin: { state: "notOffered", limitBytes: 0, olderBytes: 0 } }],
    folderWouldEmpty: true, backup: null, blocker: null
  } as unknown as DeleteCheck);
  const deleteDialog = (mode: ReviewDeleteMode, secondOpinion?: unknown) => renderToStaticMarkup(createElement(DeleteFilesDialog, {
    plan, target: { name: "Payments API", kind: "project", path: "C:\\Projects\\Payments API" }, deps, progress: null,
    onStop: noop, onClose: noop, onFinished: noop, initialMode: mode, initialChecks: { [mode]: check(mode) },
    ...(secondOpinion === undefined ? {} : { secondOpinion: secondOpinion as never })
  }));

  it("Delete: every way to delete gets its own ask, and the ways, the tick and the button stay the same", () => {
    for (const mode of ["backupThenDelete", "noBackup"] as const) {
      const without = deleteDialog(mode);
      for (const [, answer] of ANSWERS) {
        const seen: ReviewDeleteMode[] = [];
        const html = deleteDialog(mode, (picked: ReviewDeleteMode) => { seen.push(picked); return answer; });
        expect(seen).toEqual([mode]);
        expect(html).toContain("slot-probe");
        expect(html.replace(/<div class="delete-files-slot">[\s\S]*?<\/p><\/div>/u, "")).toBe(without);
      }
    }
  });

  it("Recovery's Delete permanently: the tick, the button and the counts stay the same", async () => {
    const preview = await fixtureApi.mutationFinalRemovePreview({ kind: "allEligible" });
    const render = (secondOpinion?: unknown) => renderToStaticMarkup(createElement(FinalRemoveReviewDialog, {
      preview, scope: { kind: "allEligible" }, busy: false, progress: null, result: null, error: null,
      onCancel: noop, onConfirm: noop, onStop: noop,
      ...(secondOpinion === undefined ? {} : { secondOpinion: secondOpinion as never })
    }));
    const without = render();
    for (const [, answer] of ANSWERS) {
      const seen: string[][] = [];
      const html = render(({ groupIds }: { groupIds: string[] }) => { seen.push(groupIds); return answer; });
      expect(seen).toEqual([finalRemoveReviewSelection(preview, { kind: "allEligible" }).projects.map((project) => project.groupId)]);
      expect(seen[0]?.length).toBeGreaterThan(0);
      expect(html.replace(/<div class="final-remove-second-opinion">[\s\S]*?<\/p><\/div>/u, "")).toBe(without);
    }
  });

  it("Remove from AI apps: every tick and the button stay the same, and the slot learns whether Code Hangar's list is chosen", () => {
    const project: ProjectSummary = { id: 17, name: "Payments API", path: "C:\\Projects\\Payments API", source: "scan", contextCount: 1, pinned: false, scanState: "scanned", app: "cursor", apps: ["cursor"] };
    const render = (secondOpinion?: unknown) => renderToStaticMarkup(createElement(RemoveProjectDialog, {
      project, onCancel: noop, onConfirm: noop, ...(secondOpinion === undefined ? {} : { secondOpinion: secondOpinion as never })
    }));
    const without = render();
    for (const [, answer] of ANSWERS) {
      const seen: Array<{ fromHangar: boolean }> = [];
      const html = render((choice: { fromHangar: boolean }) => { seen.push(choice); return answer; });
      expect(seen).toEqual([{ fromHangar: true }]);
      expect(html.replace(/<div class="remove-project-second-opinion">[\s\S]*?<\/p><\/div>/u, "")).toBe(without);
    }
  });

  it("Move: the advice goes only in the confirmation's extra part, which the tick and Move never read", () => {
    const move = app.slice(app.indexOf("const runMutationMove = useCallback"), app.indexOf("const runMutationRestore = useCallback"));
    expect(move).toContain('acknowledgeLabel: "I understand these files will leave the project folder.",\n      // Advice only: the tick and the Move button never read it.\n      extra: moveSecondOpinion\n');
    expect(app).toContain('const moveSecondOpinion = secondOpinionPlanJob ? secondOpinionFor({ kind: "reviewMove", planJobId: secondOpinionPlanJob }) : undefined;');
    const dialogs = read("../views/AppDialogs.tsx");
    const dialog = dialogs.slice(dialogs.indexOf("function ConfirmActionDialog("));
    const body = dialog.slice(0, dialog.indexOf("\n}\n"));
    const lines = body.split("\n").filter((line) => /\bextra\b/.test(line));
    expect(lines.length).toBeGreaterThan(2);
    for (const line of lines) expect(line).not.toMatch(/acknowledg|onConfirm|disabled/);
  });
});

describe("the four mounts in App", () => {
  it("name each place with the ids the backend expects", () => {
    expect(app).toContain("secondOpinion={secondOpinionPlanJob ? (mode, links) => deleteSecondOpinionFor(secondOpinionPlanJob, mode, links) : undefined}");
    // The plain Delete ask carries the ticked folders kept as one item too (CH-P2-23).
    expect(app).toContain('return secondOpinionFor({ kind: "reviewDelete", planJobId, mode, unlisted: links.unlisted });');
    // When a link keeps every file, the ask is about that link .
    expect(app).toContain('{ kind: "reviewDeleteLinks" as const, planJobId, mode }');
    // The folders kept as one item the person ticked go with it .
    expect(app).toContain('{ kind: "reviewDeleteLinks" as const, planJobId, mode, unlisted }');
    expect(app).toContain("context={context} linkHold={hold}");
    expect(app).toContain('secondOpinion={SecondOpinionSlot ? ({ fromHangar }) => secondOpinionFor({ kind: "appListRemoval", projectId: removeProjectTarget.id, fromHangar }) : undefined}');
    expect(app).toContain('{ kind: "recoveryDelete", previewId: finalRemoveReview.preview.previewId, digest: finalRemoveReview.preview.previewDigest, groupId: groupIds[0] }');
    // Recovery's evidence covers one project: with several selected there is no place to ask about.
    expect(app).toContain("secondOpinionFor(groupIds.length === 1\n");
    // A Second opinion reads only a finished cleanup check.
    expect(app).toContain('const secondOpinionPlanJob = SecondOpinionSlot && planJobStatus?.state === "completed" ? planJobStatus.jobId : null;');
  });

  it("load nothing in the Local edition", () => {
    expect(app).toContain('const SecondOpinionSlot = connectorFrontendBuild ? lazy(() => import("./views/SecondOpinionSlot")) : null;');
    expect(app).toContain('const LinkHoldSecondOpinion = connectorFrontendBuild ? lazy(() => import("./views/LinkHoldSecondOpinion")) : null;');
    expect(app).not.toMatch(/from "\.\/views\/LinkHoldSecondOpinion"/);
    expect(app).toContain("return SecondOpinionSlot ? <Suspense fallback={null}><SecondOpinionSlot context={context} /></Suspense> : undefined;");
    expect(app).not.toMatch(/import \{[^}]*\} from "\.\/views\/(SecondOpinionSlot|DecisionProviderReview)"/);
    expect(app).toContain('import type { DecisionContext } from "./views/SecondOpinionSlot";');
    expect(slotSource).toContain('import.meta.env.MODE === "connector" || import.meta.env.MODE === "test"');
    expect(slotSource).toContain('import type { DecisionContext } from "./DecisionProviderReview";');
  });
});

describe("the slot outside the AI Connector", () => {
  afterEach(() => { vi.unstubAllEnvs(); vi.resetModules(); });

  it("renders nothing in the Local edition, whatever place it is given", async () => {
    vi.stubEnv("MODE", "offline");
    vi.resetModules();
    const { default: Slot } = await import("../views/SecondOpinionSlot");
    for (const context of [null, { kind: "reviewMove", planJobId: "plan-1" } as const]) {
      expect(renderToStaticMarkup(createElement(Slot, { context }))).toBe("");
    }
  });

  it("says why there is nothing to ask when Recovery covers several projects", async () => {
    const { default: Slot } = await import("../views/SecondOpinionSlot");
    expect(renderToStaticMarkup(createElement(Slot, { context: null }))).toContain(SECOND_OPINION_ONE_PROJECT.replace(/'/g, "&#x27;"));
  });
});

describe("the per-ask Jev / General AI switch", () => {
  it("starts on the saved default and never swaps an entry that isn't set up", () => {
    expect(secondOpinionEntries({ source: "jev", jev: { runsAt: "openrouter" } }, true)).toEqual({ setup: "on", jev: "jev_openrouter", general: true, initial: "jev" });
    expect(secondOpinionEntries({ source: "general", jev: { runsAt: "typesafe" } }, true)).toEqual({ setup: "on", jev: "jev", general: true, initial: "general" });
    expect(secondOpinionEntries({ source: "general", jev: null }, true)).toEqual({ setup: "on", jev: null, general: true, initial: "general" });
    // General AI is off, Jev is set up: Jev can still be asked, General AI can't be picked.
    expect(secondOpinionEntries({ source: "general", jev: { runsAt: "address" } }, false)).toEqual({ setup: "on", jev: "jev_compatible", general: false, initial: "jev" });
    expect(secondOpinionEntries({ source: "general", jev: null }, false).setup).toBe("ai-off");
    // Off refuses both entries, and an unknown saved value reads as off.
    for (const config of [{ source: "off", jev: { runsAt: "typesafe" } }, { source: "jev_compatible" }, { source: "jev", jev: null }, null]) {
      expect(secondOpinionEntries(config, true)).toEqual({ setup: "off", jev: null, general: false, initial: null });
    }
  });

  const source = ts.createSourceFile("Review.tsx", reviewSource, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  function actual(name: string, bindings: Record<string, unknown>): (...args: unknown[]) => Promise<void> {
    let declaration: ts.FunctionDeclaration | undefined;
    const visit = (node: ts.Node) => { if (ts.isFunctionDeclaration(node) && node.name?.text === name) declaration = node; ts.forEachChild(node, visit); };
    visit(source);
    if (!declaration) throw new Error(`Missing ${name}`);
    const js = ts.transpileModule(declaration.getText(source), { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
    return new Function(...Object.keys(bindings), `${js}; return ${name};`)(...Object.values(bindings));
  }
  const context: DecisionContext = { kind: "reviewDelete", planJobId: "plan-9", mode: "noBackup" };
  const disclosure = { url: "https://openrouter.ai/api/alpha/decisions", requestBody: "{}", transport: "api", evidenceFingerprint: "f", source: "jev_openrouter", answeredBy: "Jev", destination: "openrouter" };
  const bindings = () => ({
    busy: false, preview: disclosure as typeof disclosure | null, place: { context }, ask: "general" as "jev" | "general" | null,
    generation: { current: 0 }, sendId: { current: "" }, invoke: vi.fn(), setBusy: vi.fn(), setAdvice: vi.fn(), setPreview: vi.fn(), setMessage: vi.fn(), setAsk: vi.fn(), onCheckOutdated: vi.fn()
  });

  it("asks the entry picked this time, for this place only", async () => {
    const b = bindings(); b.invoke.mockResolvedValue(disclosure);
    await actual("prepare", b)();
    expect(b.invoke.mock.calls).toEqual([["decision_provider_preview", { context, ask: "general" }]]);
  });

  it("sends and stops for the same place", async () => {
    const b = bindings(); b.invoke.mockResolvedValue({ evidenceFingerprint: "f", choice: "no" });
    await actual("send", b)();
    expect(b.invoke.mock.calls).toEqual([["decision_provider_send", { context, approved: disclosure, sendId: b.sendId.current }]]);
    const stop = bindings(); stop.busy = true; stop.invoke.mockResolvedValue(true);
    await actual("dismiss", stop)();
    expect(stop.invoke.mock.calls).toEqual([["decision_provider_cancel", { context, sendId: "" }]]);
  });

  it("picking the other entry is a new ask: the preview and the answer go, and nothing is sent", async () => {
    const b = bindings();
    await actual("pickAsk", b)("jev");
    expect(b.setAsk).toHaveBeenCalledWith("jev");
    expect(b.setPreview).toHaveBeenLastCalledWith(null);
    expect(b.setAdvice).toHaveBeenLastCalledWith(null);
    expect(b.generation.current).toBe(1);
    expect(b.invoke).not.toHaveBeenCalled();
    // Not while a request is on its way.
    const busy = bindings(); busy.busy = true;
    await actual("pickAsk", busy)("jev");
    expect(busy.setAsk).not.toHaveBeenCalled();
  });

  it("names the place in the IPC arguments, and a plain cleanup check keeps its old shape", () => {
    expect(secondOpinionPlace("plan-1")).toEqual({ planJobId: "plan-1" });
    expect(secondOpinionPlace(null, context)).toEqual({ context });
    expect(secondOpinionPlace(null)).toBeNull();
    expect(renderToStaticMarkup(createElement(DecisionProviderReview, {}))).toBe("");
  });

  it("offers the switch as Ask: Jev · General AI, with a reason on an entry that isn't set up", () => {
    expect(reviewSource).toContain("<legend>Ask</legend>");
    expect(reviewSource).toContain("Jev isn't set up. Open Settings › AI assistance › Second opinion. Under Who answers? choose Jev.");
    expect(reviewSource).toContain("General AI isn't set up. Open Settings › AI assistance › Set up Explain with AI.");
    expect(reviewSource).toContain("disabled={busy || !ready} onChange={() => pickAsk(entry)}");
  });
});

describe("what each place says", () => {
  const places: DecisionContext[] = [
    { kind: "cleanupCheck", planJobId: "p" },
    { kind: "reviewDelete", planJobId: "p", mode: "recycleBin" },
    { kind: "reviewMove", planJobId: "p" },
    { kind: "recoveryDelete", previewId: "id", digest: "d", groupId: "g" },
    { kind: "appListRemoval", projectId: 3, fromHangar: false }
  ];

  it("gives each place its own stable key, so a new mode, check or project is a new ask", () => {
    const keys = places.map(secondOpinionKey);
    expect(new Set(keys).size).toBe(places.length);
    expect(secondOpinionKey({ kind: "reviewDelete", planJobId: "p", mode: "noBackup" })).not.toBe(secondOpinionKey(places[1]!));
    expect(secondOpinionKey({ kind: "appListRemoval", projectId: 3, fromHangar: true })).not.toBe(secondOpinionKey(places[4]!));
    // Delete re-asks when the ticked folders kept as one item change, and not otherwise.
    const ticks = (unlisted?: { rebuildable: boolean; git: boolean; caches: boolean }) => secondOpinionKey(unlisted ? { kind: "reviewDelete", planJobId: "p", mode: "recycleBin", unlisted } : { kind: "reviewDelete", planJobId: "p", mode: "recycleBin" });
    expect(ticks()).toBe(secondOpinionKey(places[1]!));
    const everyTick = [
      ticks(),
      ticks({ rebuildable: true, git: false, caches: false }),
      ticks({ rebuildable: false, git: true, caches: false }),
      ticks({ rebuildable: false, git: false, caches: true }),
      ticks({ rebuildable: true, git: true, caches: false }),
      // The shared caches' own tick is a change like the other two .
      ticks({ rebuildable: true, git: false, caches: true })
    ];
    expect(new Set(everyTick).size).toBe(everyTick.length);
    expect(ticks({ rebuildable: true, git: false, caches: true })).not.toBe(ticks({ rebuildable: true, git: false, caches: false }));
    expect(ticks({ rebuildable: true, git: false, caches: false })).toBe(ticks({ rebuildable: true, git: false, caches: false }));
  });

  it("describes what is sent from each place without promising names that aren't there", () => {
    const body = JSON.stringify({ state: JSON.stringify({ facts: [1, 2], limitations: [], blockers: [1] }) });
    expect(describeJevRequest(body)).toBe("2 findings from this cleanup check (file and folder names, kinds and sizes), 0 limits and 1 warning. No full paths and no file contents.");
    expect(describeJevRequest(body, "recoveryDelete")).toBe("2 findings about this delete in Recovery (names of what was moved, counts and sizes), 0 limits and 1 warning. No full paths and no file contents.");
    // The Recovery findings name what was moved (decision_provider.rs recovery_evidence), so the
    // summary never promises "no file names".
    expect(describeJevRequest("not json", "recoveryDelete")).toBe("The names, counts and sizes of this delete in Recovery, exactly as shown below. No file contents.");
    expect(describeJevRequest("not json", "appListRemoval")).toBe("A few facts about this project, exactly as shown below. Never its name, its folder or any file contents.");
  });

  it("never says the answer picked a way, ticked a box or turned a button on", () => {
    const steps = reviewSource.slice(reviewSource.indexOf("const ANSWER_NEXT_STEP"), reviewSource.indexOf("function sourceCopy"));
    expect(steps.match(/^  [a-zA-Z]+: \{$/gm)).toHaveLength(6);
    expect(steps).not.toMatch(/\b(was|were|has been) (ticked|picked|chosen|selected|deleted|moved|removed)\b/i);
    expect(steps).toContain("You still choose and confirm the delete yourself.");
    expect(steps).toContain("choose how to delete these files, or back them up and move them to a recovery folder.");
  });
});
