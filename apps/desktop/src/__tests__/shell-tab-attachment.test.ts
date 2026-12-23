// @ts-expect-error Node is used only by Vitest.
import { readFileSync } from "node:fs";
import ts from "typescript";
import { describe, expect, it } from "vitest";

type Tab = { projectId: number; nodeId: number; path: string; label: string };
const source = ts.createSourceFile("App.tsx", readFileSync(new URL("../App.tsx", import.meta.url), "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
let updater: ts.ArrowFunction | undefined;
function find(node: ts.Node) {
  if (ts.isVariableDeclaration(node) && node.name.getText(source) === "openShellFileImmediately") {
    const visit = (child: ts.Node) => {
      if (ts.isCallExpression(child) && child.expression.getText(source) === "setTabs" && ts.isArrowFunction(child.arguments[0])) updater = child.arguments[0];
      ts.forEachChild(child, visit);
    };
    visit(node);
  }
  ts.forEachChild(node, find);
}
find(source);
if (!updater) throw new Error("Shell tab updater missing");
const js = ts.transpileModule(`const update = ${updater.getText(source)};`, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText;
function attach(current: Tab[], nextPreview: Tab, provisional: boolean): Tab[] {
  const normalize = (path: string) => path.replaceAll("\\", "/").toLowerCase();
  return new Function("nextPreview", "provisional", "normalizeProjectRootPath", `${js}; return update;`)({ ...nextPreview, displayName: nextPreview.label }, provisional, normalize)(current);
}
const existing: Tab = { projectId: 7, nodeId: 11, path: "C:/fixture/README.md", label: "README.md" };
const provisional: Tab = { ...existing, projectId: -1, nodeId: -2 };
const other: Tab = { projectId: 8, nodeId: 12, path: "C:/other/README.md", label: "README.md" };
describe("shell tab attachment", () => {
  it("promotes a repeated open to one tab and preserves unrelated tabs", () => {
    const first = attach([existing, other], provisional, true);
    expect(first).toHaveLength(3);
    expect(attach(first, existing, false)).toEqual([existing, other]);
  });
  it("deduplicates normalized Windows paths even when provisional is first", () => {
    expect(attach([{ ...provisional, path: "c:\\fixture\\readme.md" }, existing, other], existing, false)).toEqual([existing, other]);
  });
  it("retains the latest distinct provisional destination during background attachment", () => {
    const newer = { ...provisional, path: "C:/newer/note.md" };
    expect(attach([existing, newer], existing, false)).toEqual([existing, newer]);
  });
});
