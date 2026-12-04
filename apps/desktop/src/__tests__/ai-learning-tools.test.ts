// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { settleForSection } from "../views/AiLearningTools";

const ui = readFileSync(new URL("../views/AiLearningTools.tsx", import.meta.url), "utf8");
const connector = readFileSync(new URL("../connectorApi.ts", import.meta.url), "utf8");
const backend = readFileSync(new URL("../../../../crates/hangar-api/src/ai_assist.rs", import.meta.url), "utf8");
const api = readFileSync(new URL("../../../../crates/hangar-api/src/lib.rs", import.meta.url), "utf8");

describe("optional guided learning contract", () => {
  it("keeps every learning aid independently collapsed", () => {
    expect(ui.match(/<details/g)?.length).toBe(4);
    expect(ui).toContain("Walk me through this file");
    expect(ui).toContain("Ask about one section");
    expect(ui).toContain("Personal glossary");
    expect(ui).toContain("My notes on this file");
    expect(ui).not.toContain("<details open");
  });

  it("shows a cost preview before both provider sends", () => {
    expect(ui).toContain("costLine(selectedCost");
    expect(ui).toContain("Prepare question");
    expect(ui).toContain("costLine(followPreview.estTokens");
    expect(ui).toContain("Walk through selected");
    expect(ui).toContain("You can send up to");
    expect(ui).not.toContain("first safe 60 KiB");
  });

  it("uses dedicated connector-only commands", () => {
    for (const command of [
      "ai_walkthrough_preview",
      "ai_walkthrough_file",
      "ai_follow_up_preview",
      "ai_follow_up",
      "ai_glossary_state",
      "ai_annotations_for_node"
    ]) {
      expect(connector).toContain(`"${command}"`);
    }
  });

  it("keeps walkthrough and follow-up provider paths read-only", () => {
    for (const [start, end] of [
      ["pub(crate) fn ai_walkthrough_file_for_path", "fn follow_up_context"],
      ["pub(crate) fn ai_follow_up_for_path", "/// Full, non-truncated bytes"]
    ]) {
      const body = backend.split(start)[1]?.split(end)[0] ?? "";
      expect(body).toContain("hangar_ai::explain");
      for (const forbidden of ["write_file_content", "apply_value_edit", "hangar_mutation", "Command::new"]) {
        expect(body).not.toContain(forbidden);
      }
    }
    expect(api).toContain("AI_FOLLOW_UP_MAX_TURNS: usize = 3");
  });

  it("derives annotation anchors in Rust and never accepts glossary definitions from JS", () => {
    expect(backend).toContain("pub(crate) fn hash_snippet");
    expect(backend).toContain("unique_snippet_line_range");
    expect(connector).toContain("aiGlossaryRecord: (terms: string[])");
    expect(connector).not.toContain("aiGlossaryRecord: (term: string, definition:");
    expect(ui).toContain("Delete this local note permanently");
    expect(ui).toContain("!annotationDeleteAcknowledged");
  });
});

describe("Ask about one section: an answer only shows under the section it was asked about", () => {
  it("drops an answer, estimate or error that settles after the section changed", async () => {
    let current = "a";
    let resolve: (value: string) => void = () => undefined;
    const pending = settleForSection("a", () => current, () => new Promise<string>((done) => { resolve = done; }));
    current = "b";
    resolve("answer about a");
    expect(await pending).toEqual({ kind: "stale" });

    let reject: (error: Error) => void = () => undefined;
    const failing = settleForSection("a", () => current, () => new Promise<string>((_, fail) => { reject = fail; }));
    reject(new Error("about a"));
    expect(await failing).toEqual({ kind: "stale" });

    expect(await settleForSection("b", () => current, async () => "answer about b")).toEqual({ kind: "ok", value: "answer about b" });
    const error = new Error("about b");
    expect(await settleForSection("b", () => current, async () => { throw error; })).toEqual({ kind: "error", error });
  });

  it("the preview and the send both go through it, and the section can't change while one is out", () => {
    const sends = ui.slice(ui.indexOf("const previewFollowUp = async"), ui.indexOf("const loadGlossary = async"));
    expect(sends.match(/settleForSection\(section, \(\) => followSectionRef\.current/g)?.length).toBe(2);
    expect(sends).not.toContain("followSection,\n");
    expect(ui).toContain("<select value={followSection} disabled={followBusy}");
    expect(ui).toContain("followSectionRef.current = sectionId;");
  });
});
