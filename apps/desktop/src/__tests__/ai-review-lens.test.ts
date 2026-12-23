// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const ui = readFileSync(new URL("../views/AiAssist.tsx", import.meta.url), "utf8");
const connector = readFileSync(new URL("../connectorApi.ts", import.meta.url), "utf8");
const tasks = readFileSync(new URL("../aiTasks.ts", import.meta.url), "utf8");
const backend = readFileSync(new URL("../../../../crates/hangar-api/src/ai_assist.rs", import.meta.url), "utf8");

describe("AI review lens contract", () => {
  it("offers Explain and Review code as separate persisted tasks", () => {
    // The lens type moved to the shared task store so the shell can build a task
    // key without loading the lazily-imported AI chunk. The contract is
    // unchanged: two lenses, two separately persisted tasks.
    expect(tasks).toContain('export type AiLens = "explain" | "review"');
    expect(ui).toContain("Review code");
    expect(ui).toContain("a list of risks to check");
    expect(ui).toContain("Nothing is edited or run");
    expect(ui).toContain("startAiStreamingTask(key, lens");
  });

  it("uses dedicated read-only IPC commands for files and selections", () => {
    expect(connector).toContain('"ai_review_file"');
    expect(connector).toContain('"ai_review_text"');
    expect(connector).toContain('"ai_read_stream"');
  });

  it("asks evidence-led questions and explicitly forbids rewrites", () => {
    expect(backend).toContain("be-careful");
    expect(backend).toContain("double-check");
    expect(backend).toContain("heads-up");
    expect(backend).toContain("Example:");
    expect(backend).toContain("Do not rewrite code");
    expect(backend).toContain("same read and secret gates as Explain");
  });

  it("renders the fixed review vocabulary and keeps malformed small-model output", () => {
    expect(ui).toContain("parseAiReviewSections");
    expect(ui).toContain("use the usual checklist layout, so here&apos;s its whole answer as written");
    expect(ui).toContain("Nothing was left out");
  });
});
