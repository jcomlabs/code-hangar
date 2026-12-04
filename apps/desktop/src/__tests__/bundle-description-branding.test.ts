// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// Owner decision (2026-09-24, the product contract; the interface wording contract): services are
// named only where the person picked them. The installer and Windows show the bundle
// descriptions to everyone, before anything is picked, so they name no AI service or company.
// Naming the person's own installed AI apps side by side is a separate rule and stays.
const TAURI_DIR = new URL("../../src-tauri/", import.meta.url);
const SERVICE_NAMES = /ChatGPT|OpenAI|TypeSafe|OpenRouter|Anthropic/g;
const INSTALLED_APP_LISTS = ["(Claude, Cursor, ChatGPT and more)"];

function descriptions(): Array<{ file: string; field: string; text: string }> {
  const files = (readdirSync(TAURI_DIR) as string[]).filter((name) => /^tauri(\..+)?\.conf\.json$/.test(name));
  expect(files).toContain("tauri.connector.conf.json");
  const found: Array<{ file: string; field: string; text: string }> = [];
  for (const file of files) {
    const config = JSON.parse(readFileSync(new URL(file, TAURI_DIR), "utf8") as string);
    for (const field of ["shortDescription", "longDescription"]) {
      const text = config?.bundle?.[field];
      if (typeof text === "string") found.push({ file, field, text });
    }
  }
  return found;
}

describe("installer descriptions", () => {
  it("name no AI service or company as if it were built in", () => {
    const all = descriptions();
    expect(all.some((entry) => entry.file === "tauri.connector.conf.json" && entry.field === "longDescription")).toBe(true);
    for (const { file, field, text } of all) {
      const rest = INSTALLED_APP_LISTS.reduce((value, allowed) => value.split(allowed).join(""), text);
      expect(rest.match(SERVICE_NAMES), `${file} ${field}`).toBeNull();
    }
  });

  it("describe freeing space truthfully: the three ways to delete, not an always-first backup", () => {
    const all = descriptions();
    for (const { file, field, text } of all) {
      expect(text, `${file} ${field}`).not.toMatch(/backed up and checked first|always backed up|backed up first/i);
    }
    const local = all.find((entry) => entry.file === "tauri.conf.json" && entry.field === "longDescription")!;
    expect(local.text).toContain("back up, then delete (recommended)");
    expect(local.text).toContain("send to the Recycle Bin");
    expect(local.text).toContain("delete permanently, which asks you again");
    // The Local edition's installer text says nothing about the optional AI help.
    for (const entry of all.filter((candidate) => candidate.file === "tauri.conf.json")) {
      expect(entry.text).not.toMatch(/AI help|Explain with AI|Second opinion|Jev|online AI|connect/i);
    }
  });

  it("describe Second opinion by its name, not as one company's service", () => {
    const connector = descriptions().find((entry) => entry.file === "tauri.connector.conf.json" && entry.field === "longDescription")!;
    expect(connector.text).toContain("Second opinion");
    expect(connector.text).not.toContain("Codex with your");
  });

  it("uses the current words for a local AI and for what Connect gives (DOC-11)", () => {
    const connector = descriptions().find((entry) => entry.file === "tauri.connector.conf.json" && entry.field === "longDescription")!;
    expect(connector.text).toContain("a local AI model on your PC");
    expect(connector.text).not.toContain("a server you run on this PC");
    expect(connector.text).not.toContain("only the permissions you give them");
    expect(connector.text).toContain("every move or delete still waits for your approval in Code Hangar");
  });
});
