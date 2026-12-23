// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { graphDetailText, graphNodeSummary } from "../views/ProjectHomeViews";
import { lineCount, lineWord } from "../views/RecapView";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;

describe("File links details keep their own case", () => {
  it("capitalises only the first letter and spells model acronyms the usual way", () => {
    const summary = graphNodeSummary({
      graphKind: "model:lora",
      details: ["Safetensors header", "Architecture: stable-diffusion-xl-base-v1", "for sdxl", "2 tensors"],
      physicalBytes: null,
      sharedProjectIds: [1, 2]
    });
    expect(summary).toBe("LoRA · Safetensors header · Architecture: stable-diffusion-xl-base-v1 · for SDXL · 2 tensors · shared by 2 projects");
    expect(graphNodeSummary({ graphKind: "model:vae", details: [], physicalBytes: null, sharedProjectIds: [] })).toBe("VAE");
    expect(graphNodeSummary({ graphKind: "model:checkpoint", details: [], physicalBytes: null, sharedProjectIds: [] })).toBe("Checkpoint");
    expect(graphDetailText("gguf and onnx files, loras, my_vae_v2")).toBe("GGUF and ONNX files, LoRAs, my_VAE_v2");
    // A word that only contains an acronym stays as written.
    expect(graphDetailText("lorax vaegan")).toBe("lorax vaegan");
    // The stylesheet no longer Title-Cases every word.
    expect(read("../styles.css")).not.toMatch(/\.graph-node-list button > small,\s*\.graph-issue-list button > small \{[^}]*text-transform: capitalize/);
  });
});

describe("What changed totals read as counts", () => {
  it("agrees the word with the number and never shows a sign", () => {
    expect(`${lineCount(1)} ${lineWord(1)} removed`).toBe("1 line removed");
    expect(`${lineCount(0)} ${lineWord(0)} removed`).toBe("0 lines removed");
    expect(`${lineCount(12)} ${lineWord(12)} added`).toBe("12 lines added");
    expect(lineCount(-3)).toBe(0);
    const recap = read("../views/RecapView.tsx");
    expect(recap).not.toContain("<strong>-{changeSet.removedLines}</strong>");
    expect(recap).toContain("<strong>{lineCount(changeSet.removedLines)}</strong> {lineWord(changeSet.removedLines)} removed");
  });
});

describe("other wording and colors", () => {
  it("names the CLI in the CLI card, not manual setup", () => {
    const settings = read("../views/SettingsView.tsx");
    expect(settings).toContain('notCompiledMessage="This version of Code Hangar doesn\'t include CLI pairing."');
    expect(settings).not.toContain('status?.message ?? "This version of Code Hangar doesn\'t include CLI pairing."');
  });

  it("keeps the General AI option help to two paragraphs", () => {
    const assist = read("../views/AiAssist.tsx");
    const start = assist.indexOf('<HelpPopover title="Which option should I pick?" compact>');
    const body = assist.slice(start, assist.indexOf("</HelpPopover>", start));
    expect(start).toBeGreaterThan(0);
    expect(body.match(/<p>/g)).toHaveLength(2);
  });

  it("gives dark mode readable Review & clean tabs, status pills and section labels", () => {
    const styles = read("../styles.css");
    const oled = styles.slice(styles.indexOf('.app-shell[data-theme="oled"] .tool-workspace-copy > span,'));
    expect(oled).toContain('.app-shell[data-theme="oled"] .project-home-intro > span {\n  color: #80fff0;');
    expect(oled).toContain('.app-shell[data-theme="oled"] .organize-tabs button.active {\n  color: #03201c;');
    expect(oled).toContain('.app-shell[data-theme="oled"] .safe-manage-status.ready {');
  });
});
