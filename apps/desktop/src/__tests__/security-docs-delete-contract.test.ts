import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

/**
 * SECURITY_INVARIANTS.md is the contract the delete and Second opinion work is built
 * against . These guards keep
 * the promises that protect people from being dropped by a later edit, and keep the
 * names the contract gives (grant kinds, fixed endpoints, pinned models) in step with
 * the code that implements them.
 */
const read = (relative: string) =>
  (readFileSync(new URL(relative, import.meta.url), "utf8") as string).replace(/\r\n/g, "\n");

const invariants = () => read("../../../../SECURITY_INVARIANTS.md");

/** One `## ` section, with line wrapping folded to single spaces. */
function section(text: string, heading: string): string {
  const start = text.indexOf(`\n${heading}`);
  expect(start, `${heading} is missing`).toBeGreaterThanOrEqual(0);
  const next = text.indexOf("\n## ", start + heading.length + 1);
  return text.slice(start, next === -1 ? undefined : next).replace(/\s+/g, " ");
}

/** The unit variants of `pub enum ConfirmAction`, comments and attributes ignored. */
function confirmActions(source: string): string[] {
  const body = /pub enum ConfirmAction\s*\{([^}]*)\}/.exec(source)?.[1];
  expect(body, "ConfirmAction enum not found in confirm.rs").toBeTruthy();
  return (body ?? "")
    .split("\n")
    .map((line) => line.replace(/\/\/.*$/, "").trim())
    .filter((line) => line && !line.startsWith("#["))
    .map((line) => /^([A-Z][A-Za-z0-9]*)/.exec(line)?.[1])
    .filter((name): name is string => Boolean(name));
}

describe("Gate 3: deleting from Review & clean", () => {
  it("names the three modes and the limits every mode keeps", () => {
    const gate = section(invariants(), "## Gate 3");
    for (const promise of [
      "except through the Review & clean delete modes below, which the person chooses explicitly for one reviewed cleanup check",
      "*Back up, then delete*; *Send to the Recycle Bin*; *Delete permanently, no backup*. Only a person can use them: in the app, or",
      "by saying yes to both native questions an AI total control v2 delete request raises.",
      "never includes shared, external-hardlink, link or cloud-synced entries",
      "journals the operation and every item before the first side effect, and each item's delete intent before its disposition",
      "never invokes the elevated helper and never creates a recovery-folder entry",
      "Code Hangar deletes that backup only when you delete it in Recovery",
      "keeps every link (junction, symbolic link or other reparse point) and every cloud-synced entry of the reviewed list in place instead of refusing the whole list",
      "it is never read, followed or deleted, and neither is what it points to",
      "The backend requires the dialog's explicit acknowledgement and a shown count equal to the reviewed count.",
      "If Windows deleted instead, Code Hangar puts the files back from those names, reports it and stops.",
      "This mode is switched on in code (`RECYCLE_MODE_READY`",
      "These actions are never resumed, never rolled back and never reported as undone",
    ]) {
      expect(gate, promise).toContain(promise);
    }
  });

  // Owner decision of 12 Oct 2026 (AI total control v2): AI apps may ASK for a delete; only
  // the person decides, twice in Windows, and only the desktop carries it out.
  it("lets connected AI apps only ask for a delete, which the person confirms twice", () => {
    const connectedApps = section(invariants(), "## Connected AI apps");
    expect(connectedApps).toContain("Approval and execution of every cleanup remain in the desktop.");
    expect(connectedApps).toContain("Filing changes nothing.");
    expect(connectedApps).toContain("The MCP server and the CLI never execute anything.");
    expect(connectedApps).toContain("Moves, deletes and folder changes are never confirmed in the AI app.");
    expect(connectedApps).toContain("A delete is asked twice");
    expect(connectedApps).toContain("only the grant from the delete's own native question with the exact list starts it");
    expect(connectedApps).toContain("The shared internal protocol retains the legacy cleanup request enum values so old clients receive a fixed denial");
  });

  it("states how a backup is deleted in Recovery", () => {
    const gate = section(invariants(), "## Gate 3");
    expect(gate).not.toContain("Code Hangar never deletes that backup.");
    for (const promise of [
      "**Delete a backup (Recovery).**",
      "*Delete permanently, no backup* with a recorded matching BLAKE3",
      "have this backup as their only verified copy",
      "the backend refuses the delete without the \"I understand\" acknowledgement",
      "while any file in a recovery folder still points at the backup",
      "Only the files its manifest records are deleted, each only when its path lies strictly inside the backup folder",
      "no link is ever followed",
    ]) {
      expect(gate, promise).toContain(promise);
    }
    const removal = read("../../../../docs/PERMANENT_REMOVAL.md").replace(/\s+/g, " ");
    expect(removal).not.toContain("Code Hangar never deletes that backup.");
    expect(removal).toContain("Code Hangar deletes that backup only when you delete it in Recovery");
    expect(removal).toContain("### Deleting a backup");
    // The engine and its commands exist, and their names keep them away from connected apps.
    expect(read("../../../../crates/hangar-mutation/src/backup_delete.rs")).toContain("pub fn delete(");
    expect(read("../../../../apps/desktop/src-tauri/src/main.rs")).toContain("async fn mutation_delete_backup_start(");
  });

  it("names every irreversible grant kind the code defines", () => {
    const gate = section(invariants(), "## Gate 3");
    const start = gate.indexOf("- Irreversible grants exist only");
    expect(start, "the grant rule is missing from Gate 3").toBeGreaterThanOrEqual(0);
    const end = gate.indexOf(" - ", start + 2);
    const grantRule = gate.slice(start, end === -1 ? undefined : end);
    // EnterMutationMode is the one-use permission for backup and move, not an irreversible grant.
    const irreversible = confirmActions(read("../../../../crates/hangar-mutation/src/confirm.rs")).filter(
      (kind) => kind !== "EnterMutationMode"
    );
    expect(irreversible).toContain("PermanentDelete");
    for (const kind of irreversible) {
      expect(grantRule, `grant kind ${kind} is not named in SECURITY_INVARIANTS.md`).toContain(`\`${kind}\``);
    }
  });

  it("states the size bound and the Recycle Bin switch the engine really has", () => {
    const removal = read("../../../../docs/PERMANENT_REMOVAL.md").replace(/\s+/g, " ");
    const engine = read("../../../../crates/hangar-mutation/src/review_delete.rs");
    const bound = /REVIEW_DELETE_MAX_OBJECTS:\s*u32\s*=\s*([\d_]+)/.exec(engine)?.[1];
    expect(bound, "REVIEW_DELETE_MAX_OBJECTS not found in review_delete.rs").toBeTruthy();
    const shown = Number((bound ?? "").replace(/_/g, "")).toLocaleString("en-US");
    expect(removal).toContain(`at most ${shown} objects (\`REVIEW_DELETE_MAX_OBJECTS\``);
    expect(read("../../../../crates/hangar-mutation/src/recycle.rs")).toMatch(
      /pub const RECYCLE_MODE_READY:\s*bool\s*=/
    );
    expect(read("../../../../crates/hangar-mutation/src/recycle.rs")).toMatch(
      /pub const RECYCLE_MODE_READY:\s*bool\s*=\s*true;/
    );
    expect(removal).toContain("`RECYCLE_MODE_READY = true`");
  });

  it("no longer calls permanent removal off by default", () => {
    const security = read("../../../../SECURITY.md").replace(/\s+/g, " ");
    expect(security).not.toContain("disabled by default");
    expect(security).toContain("Permanent removal is never automatic");
  });
});

describe("Second opinion: two AI entries", () => {
  it("keeps the entries' keys apart and never lets an answer decide", () => {
    const advice = section(invariants(), "## Optional decision advice boundary");
    for (const promise of [
      "Connector has two AI entries, Jev and General AI",
      "Explain with AI uses only General AI.",
      "A Jev key is never used by General AI and a General AI key never by Jev, even when both use OpenRouter.",
      "`jev` becomes Jev at TypeSafe, `jev_compatible` becomes Jev at another address",
      "`explain_ai` becomes General AI",
      "No redirect, automatic fallback or other endpoint receives a Jev key.",
      "No model is bundled, downloaded or run by Code Hangar",
      "The answer never selects a delete mode, ticks an acknowledgement, enables a button, passes a link hold or replaces a confirmation.",
      "The person can independently review a link warning and make that local choice without any model answer, then confirms the action as usual.",
    ]) {
      expect(advice, promise).toContain(promise);
    }
  });

  it("documents the fixed endpoints and the latest-Jev names the transport really uses", () => {
    const advice = section(invariants(), "## Optional decision advice boundary");
    const transport = read("../../../../crates/hangar-ai/src/decision.rs");
    // Maximum compatibility : both fixed places ask for the latest Jev.
    for (const literal of ["https://api.typesafe.ai/v1/systemone", "https://openrouter.ai/api/alpha/decisions", "jev-latest", "~typesafe/jev-latest"]) {
      expect(transport, `decision.rs no longer uses ${literal}`).toContain(`"${literal}"`);
      expect(advice, `SECURITY_INVARIANTS.md no longer names ${literal}`).toContain(literal);
    }
    expect(transport).toContain('const TYPESAFE_LATEST_MODEL: &str = "jev-latest";');
    expect(transport).toContain('const OPENROUTER_LATEST_MODEL: &str = "~typesafe/jev-latest";');
    const flat = advice.split(/\s+/).join(" ");
    for (const promise of [
      "so a new Jev (1.14 and later) keeps working without a new Code Hangar",
      "the answer's shape, choice, probability and confidence checks apply unchanged to every revision"
    ]) {
      expect(flat).toContain(promise);
    }
    // Keys never cross entries , and a test pins it.
    expect(advice).toContain("an OpenRouter key saved for Jev is only ever used for Jev");
    expect(transport).toContain("fn keys_never_cross_entries()");
  });
});
