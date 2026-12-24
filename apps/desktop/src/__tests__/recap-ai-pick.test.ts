import { describe, expect, it } from "vitest";
import { codeFilesNotReadNote } from "../documentSearch";
import { recapPickShown, type RecapPick } from "../recapAiPick";
import type { SessionChangeSet } from "../types";

const changes = (edits: number) => ({ files: [{ path: "src/app.ts", edits: Array.from({ length: edits }) }] }) as unknown as SessionChangeSet;

describe("the edit picked to be explained", () => {
  it("stays while the same changes are shown", () => {
    const shown = changes(2);
    const pick: RecapPick = { filePath: "src/app.ts", editIndex: 1, changes: shown };
    expect(recapPickShown(pick, "learn", shown)).toEqual({ selection: pick, mode: "learn" });
    expect(recapPickShown(null, "check", shown)).toEqual({ selection: null, mode: "check" });
  });

  it("is let go once the changes were read again: the same number can be another edit", () => {
    const pick: RecapPick = { filePath: "src/app.ts", editIndex: 1, changes: changes(2) };
    expect(recapPickShown(pick, "learn", changes(3))).toEqual({ selection: null, mode: "story" });
    expect(recapPickShown(pick, "check", changes(2))).toEqual({ selection: null, mode: "check" });
  });
});

it("a code search cut short asks for a smaller folder when one is set", () => {
  const cut = { truncated: true, shown: 1, limit: 50, level: "code" as const };
  expect(codeFilesNotReadNote({ ...cut, oneProject: true, folder: "" })).toContain("Add a folder");
  expect(codeFilesNotReadNote({ ...cut, oneProject: true, folder: "src" })).toBe("Code Hangar didn't get to every code file. Choose a smaller folder under More filters.");
  expect(codeFilesNotReadNote({ ...cut, oneProject: false, folder: "src" })).toContain("Search one project");
});
