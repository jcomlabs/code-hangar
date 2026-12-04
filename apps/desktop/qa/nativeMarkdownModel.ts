import type { FilePreview, MarkdownLink, NavItem, ProjectSummary } from "../src/types";

export interface NativeMarkdownCase {
  id: string;
  source: string;
  sourceSha256: string;
  renderedHtml: string;
  headings: string[];
  links: MarkdownLink[];
  assertions: string[];
}

export interface NativeMarkdownArtifact {
  schemaVersion: 1;
  provenance: {
    kind: "native-renderer-corpus";
    syntheticInputs: true;
    nativeExecution: "passed";
    generatedAt: string;
    gitCommit: string;
    workingTreeDirty: boolean;
    assertionCount: number;
    boundary: string;
    [key: string]: unknown;
  };
  cases: NativeMarkdownCase[];
}

const record = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const strings = (value: unknown): value is string[] => Array.isArray(value) && value.every((item) => typeof item === "string");

/** Validate only the artifact contract. Do not regenerate/sanitize/rewrite its
 * native HTML: the real reader must receive the exact output under review. */
export function readNativeMarkdownArtifact(value: unknown): NativeMarkdownArtifact {
  if (!record(value) || value.schemaVersion !== 1 || !record(value.provenance) || !Array.isArray(value.cases) || value.cases.length === 0) throw new Error("Missing native Markdown corpus schema/provenance/cases.");
  const provenance = value.provenance;
  if (provenance.kind !== "native-renderer-corpus" || provenance.syntheticInputs !== true || provenance.nativeExecution !== "passed"
    || typeof provenance.generatedAt !== "string" || typeof provenance.gitCommit !== "string" || typeof provenance.workingTreeDirty !== "boolean"
    || typeof provenance.assertionCount !== "number" || typeof provenance.boundary !== "string") throw new Error("This artifact is not a passed, provenance-labelled synthetic native run.");
  const ids = new Set<string>();
  for (const sample of value.cases) {
    if (!record(sample) || typeof sample.id !== "string" || !sample.id || ids.has(sample.id)
      || typeof sample.source !== "string" || typeof sample.renderedHtml !== "string" || typeof sample.sourceSha256 !== "string"
      || !/^[a-f\d]{64}$/i.test(sample.sourceSha256) || !strings(sample.headings) || !strings(sample.assertions)
      || !Array.isArray(sample.links) || !sample.links.every((link) => record(link) && typeof link.label === "string" && typeof link.target === "string" && typeof link.isRemote === "boolean")) {
      throw new Error("Native corpus case identity, source, HTML or metadata is invalid.");
    }
    ids.add(sample.id);
  }
  return value as unknown as NativeMarkdownArtifact;
}

export const QA_PROJECT_ID = -904000;
export const qaNodeId = (index: number) => -904001 - index;
export const qaCasePath = (sample: NativeMarkdownCase) => `qa-native-corpus/${sample.id}.md`;

export function qaProject(artifact: NativeMarkdownArtifact): ProjectSummary {
  return { id: QA_PROJECT_ID, name: "Native renderer · synthetic QA corpus", path: "qa-native-corpus/", source: "QA scaffold — not a disk project", contextCount: artifact.cases.length, pinned: false, scanState: "scanned" };
}

export function qaTree(artifact: NativeMarkdownArtifact): NavItem[] {
  return artifact.cases.map((sample, index) => ({
    id: qaNodeId(index), projectId: QA_PROJECT_ID, nodeId: qaNodeId(index), parentNavId: null,
    path: qaCasePath(sample), displayPath: qaCasePath(sample), displayName: `${sample.id}.md`, itemKind: "file", priority: index,
    isContext: true, isMarkdown: true, isSensitive: false, childCount: 0, fullyScanned: true, collapseDefault: false,
    aggregateBytesPartial: false, cloudOnly: false, children: []
  }));
}

export function qaPreview(sample: NativeMarkdownCase, index: number, mode: "source" | "rendered"): FilePreview {
  return {
    nodeId: qaNodeId(index), projectId: QA_PROJECT_ID, path: qaCasePath(sample), displayPath: qaCasePath(sample), displayName: `${sample.id}.md`,
    mode, state: "ready", fileKind: "markdown", source: sample.source, renderedHtml: sample.renderedHtml,
    headings: sample.headings, links: sample.links,
    // Readiness/limits are display scaffolding, never native disk/truncation proof.
    truncated: false, previewLimitBytes: new TextEncoder().encode(sample.source).length, wasRevealed: false
  };
}

export function isQaSameDocumentFragment(target: string): boolean {
  return target.startsWith("#");
}
