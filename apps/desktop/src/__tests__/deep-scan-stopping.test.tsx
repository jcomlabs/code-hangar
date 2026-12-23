// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import * as React from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { AlertTriangle, CheckCircle2, Loader2, Radar, X } from "lucide-react";
import ts from "typescript";
import { describe, expect, it, vi } from "vitest";
import { deepScanUsesIndeterminateProgress } from "../addProjectsDialog";
import { deepScanTerminalPercent, deepScanTerminalPresentation, type DeepScanOutcome } from "../deepScanState";
import { scanProgressParts } from "../scanProgress";
import type { ScanStatus } from "../types";

interface PanelProps {
  progress: {
    phase: "building" | "done";
    outcome?: DeepScanOutcome;
    stages: Array<{ label: string }>;
    projectsFound: number;
    sessionsFound: number;
    addedCount: number;
    note: string;
    scanJobId: string | null;
  };
  scanStatus: ScanStatus;
  buildProjects: [];
  onHide: () => void;
  onRetry: () => void;
  onStop: () => void;
}

// Evaluate the actual panel component (lazy-loaded by App), not a copied button or presentation
// model. Only the DOM focus hook is substituted: this test does not mount a UI.
const source = ts.createSourceFile("DeepScanProgressOverlay.tsx", readFileSync(new URL("../views/DeepScanProgressOverlay.tsx", import.meta.url), "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
const declaration = source.statements.find((node): node is ts.FunctionDeclaration => ts.isFunctionDeclaration(node) && node.name?.text === "DeepScanProgressOverlay");
if (!declaration) throw new Error("Actual DeepScanProgressOverlay not found");
const output = ts.transpileModule(declaration.getText(source), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.React }
}).outputText;
const bindings = {
  React, AlertTriangle, CheckCircle2, Loader2, Radar, X,
  deepScanTerminalPercent, deepScanTerminalPresentation, deepScanUsesIndeterminateProgress, scanProgressParts,
  useDialogFocusTrap: () => ({ dialogRef: { current: null }, onDialogKeyDown: () => undefined })
};
const Panel = new Function(...Object.keys(bindings), `${output}; return DeepScanProgressOverlay;`)(...Object.values(bindings)) as (props: PanelProps) => React.ReactElement;

function props(state: string, scanPhase: string = "finalizing"): PanelProps {
  return {
    progress: { phase: "building", stages: [], projectsFound: 1, sessionsFound: 0, addedCount: 1, note: "Updating local tree sizes.", scanJobId: "synthetic-scan" },
    scanStatus: {
      jobId: "synthetic-scan", state, scanPhase, scannedFiles: 100, estimatedTotalFiles: 100,
      indexedDocuments: 5, startedAtMs: Date.now() - 5000, updatedAtMs: Date.now(), partial: false,
      rootIds: [7], rootPaths: ["C:\\synthetic-project"], currentPath: null, error: null, message: "Finalizing."
    },
    buildProjects: [], onHide: vi.fn(), onRetry: vi.fn(), onStop: vi.fn()
  };
}

function buttonFor(node: React.ReactNode, onClick: () => void, label?: string): React.ReactElement<React.ButtonHTMLAttributes<HTMLButtonElement>> | null {
  if (!React.isValidElement<{ children?: React.ReactNode; onClick?: () => void }>(node)) return null;
  if (node.type === "button" && node.props.onClick === onClick && (label === undefined || node.props.children === label)) return node;
  for (const child of React.Children.toArray(node.props.children)) {
    const found = buttonFor(child, onClick, label);
    if (found) return found;
  }
  return null;
}

describe("actual Deep Scan stop control", () => {
  it("explains why mapped projects may leave no new visible candidates", () => {
    const input = props("completed");
    input.progress.phase = "done";
    input.progress.outcome = "mapped";
    input.progress.addedCount = 0;
    input.progress.projectsFound = 3;
    input.progress.scanJobId = null;
    const html = renderToStaticMarkup(Panel(input));
    expect(html).toContain("Found in total includes projects already in Code Hangar");
    expect(html).toContain("nothing new was found with the current filters");
    expect(html).not.toContain("Your projects are ready");
    expect(html).not.toContain("Inventory ready");
    expect(buttonFor(Panel(input), input.onStop)).toBeNull();
  });

  it.each(["finalizing", "cancelling"])("acknowledges cancelling during %s without claiming completion", (phase) => {
    const input = props("cancelling", phase);
    const tree = Panel(input);
    const stop = buttonFor(tree, input.onStop);
    expect(stop?.props.children).toBe("Stopping");
    expect(stop?.props.disabled).toBe(true);
    const hide = buttonFor(tree, input.onHide, "Hide and keep working");
    expect(hide).not.toBeNull();
    expect(hide?.props.disabled).not.toBe(true);
    const html = renderToStaticMarkup(tree);
    expect(html).toContain("Hide and keep working");
    expect(html).not.toContain("Your projects are ready");
    expect(html).not.toContain("Inventory ready");
    expect(html).not.toContain("<strong>Done</strong>");
    expect(html).not.toContain("100%");
    expect(input.onStop).not.toHaveBeenCalled();
  });

  it("keeps Stop available while genuinely finalizing, even when all estimated files were visited", () => {
    const input = props("running");
    const tree = Panel(input);
    const stop = buttonFor(tree, input.onStop);
    expect(stop?.props.children).toBe("Stop scanning");
    expect(stop?.props.disabled).not.toBe(true);
    expect(buttonFor(tree, input.onHide, "Hide and keep working")?.props.disabled).not.toBe(true);
    const html = renderToStaticMarkup(tree);
    expect(html).toContain("Adding up folder sizes");
    expect(html).not.toContain("100%");
    expect(html).not.toContain("Your projects are ready");
    expect(html).not.toContain("Inventory ready");
  });

  it.each(["cancelled", "completed"] as const)("removes Stop only when the panel records terminal %s", (outcome) => {
    const input = props(outcome, outcome);
    input.progress.phase = "done";
    input.progress.outcome = outcome;
    const tree = Panel(input);
    expect(buttonFor(tree, input.onStop)).toBeNull();
    const html = renderToStaticMarkup(tree);
    if (outcome === "completed") {
      expect(html).toContain("Your projects are ready");
      expect(html).toContain("<strong>Done</strong>");
    } else {
      expect(html).toContain("Resume scan");
      expect(html).not.toContain("Your projects are ready");
      expect(html).not.toContain("Inventory ready");
      expect(html).not.toContain("<strong>Done</strong>");
    }
  });
});
