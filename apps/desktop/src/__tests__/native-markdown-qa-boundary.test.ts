import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { isQaSameDocumentFragment, qaPreview, qaTree, readNativeMarkdownArtifact } from "../../qa/nativeMarkdownModel";

// Shape-only test data, deliberately not imported by the executable QA entry.
const contractExample = () => ({
  schemaVersion: 1,
  provenance: { kind: "native-renderer-corpus", syntheticInputs: true, nativeExecution: "passed", generatedAt: "shape-test-only", gitCommit: "test", workingTreeDirty: false, assertionCount: 1, boundary: "Contract test only — not native execution evidence." },
  cases: [{ id: "contract-only", source: "# Source", sourceSha256: "a".repeat(64), renderedHtml: "<h1>Native contract example</h1>", headings: ["Native contract example"], links: [], assertions: ["contract-only"] }]
});

describe("isolated native Markdown QA entry", () => {
  it("requires the native provenance contract and unique case identities, with no fallback", () => {
    expect(readNativeMarkdownArtifact(contractExample()).cases).toHaveLength(1);
    for (const key of ["nativeExecution", "syntheticInputs", "kind"]) {
      const value = contractExample();
      Object.assign(value.provenance, { [key]: "not-native" });
      expect(() => readNativeMarkdownArtifact(value)).toThrow();
    }
    const duplicate = contractExample();
    duplicate.cases.push(duplicate.cases[0]);
    expect(() => readNativeMarkdownArtifact(duplicate)).toThrow();
    expect(() => readNativeMarkdownArtifact({})).toThrow();
  });

  it("passes artifact HTML/source/metadata unchanged to display scaffolding and indexes every supplied case", () => {
    const artifact = readNativeMarkdownArtifact(contractExample());
    const sample = artifact.cases[0];
    const preview = qaPreview(sample, 0, "rendered");
    expect(preview.renderedHtml).toBe(sample.renderedHtml);
    expect(preview.source).toBe(sample.source);
    expect(preview.headings).toBe(sample.headings);
    expect(preview.links).toBe(sample.links);
    expect(qaPreview(sample, 0, "source").renderedHtml).toBe(sample.renderedHtml);
    expect(qaTree(artifact)).toHaveLength(artifact.cases.length);
    expect(qaTree(artifact)[0].nodeId).toBe(preview.nodeId);
  });

  it("allows only same-document fragment targets through the real reader handler", () => {
    expect(isQaSameDocumentFragment("#note")).toBe(true);
    expect(isQaSameDocumentFragment("#")).toBe(true);
    for (const target of ["docs/a.md#part", "https://example.invalid/", "file:///C:/note.md", "//server/file", ""]) expect(isQaSameDocumentFragment(target)).toBe(false);
  });

  it("keeps the static artifact and harness outside the product entry and adds no fetch/IPC/parser path", () => {
    const entry = readFileSync(new URL("../../qa/nativeMarkdown.tsx", import.meta.url), "utf8") as string;
    const harness = readFileSync(new URL("../../qa/NativeMarkdownHarness.tsx", import.meta.url), "utf8") as string;
    const model = readFileSync(new URL("../../qa/nativeMarkdownModel.ts", import.meta.url), "utf8") as string;
    const index = readFileSync(new URL("../../index.html", import.meta.url), "utf8") as string;
    const main = readFileSync(new URL("../main.tsx", import.meta.url), "utf8") as string;
    const vite = readFileSync(new URL("../../vite.config.ts", import.meta.url), "utf8") as string;
    expect(entry).toContain('import nativeCorpus from "../../../target/qa/markdown-renderer/native-corpus.json"');
    expect(entry).toContain('!import.meta.env.DEV || "__TAURI_INTERNALS__" in window');
    expect(harness).toContain('<ProjectCenterView {...readerProps} />');
    expect(harness).toContain("No IPC, disk access, installation or native-app acceptance");
    expect(harness).toContain("available: false");
    expect(harness).toContain("connectorBuild: false");
    expect(harness).toContain("event.preventDefault(); event.stopPropagation()");
    expect([entry, harness, model].join("\n")).not.toMatch(/\bfetch\s*\(|\binvoke\s*\(|renderMarkdownSafe\s*\(|dangerouslySetInnerHTML/);
    expect(index).toContain('/src/main.tsx');
    expect(`${index}\n${main}`).not.toContain("qa/");
    expect(vite).not.toMatch(/\binput\s*:/);
  });
});
