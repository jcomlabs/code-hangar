// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { createConnectorFixtureApi } from "../connectorFixtures";
import { AiPrivateGrantsList, AiRequestSettingsCard, approvedRequestResult, isAiRequestKind } from "../views/SettingsView";

const source = (file: string) => readFileSync(new URL(`../${file}`, import.meta.url), "utf8") as string;
const settings = source("views/SettingsView.tsx");
const main = source("../src-tauri/src/main.rs");

describe("Requests from AI apps in Settings (AI Connector only)", () => {
  it("names the five request kinds and says what each approval did", () => {
    for (const kind of ["ai_add_folder", "ai_backup", "ai_move", "ai_delete", "ai_setting"]) {
      expect(isAiRequestKind(kind)).toBe(true);
      expect(approvedRequestResult({ kind, agentName: "Claude" }, null, {}).text).not.toBe("Approved.");
    }
    for (const kind of ["backup_protected", "move_to_holding", "final_remove", "comment_edit", "read_body"]) {
      expect(isAiRequestKind(kind)).toBe(false);
    }
    expect(approvedRequestResult({ kind: "ai_move", agentName: "Claude" }, null, {})).toEqual({
      text: "Approved. Backed up and moved to your recovery folder for AI requests. Nothing is deleted: you can restore them from Recovery.",
      recovery: true
    });
  });

  it("lets only the person pick the folders, in a picker, and confirms the change in Windows", () => {
    const html = renderToStaticMarkup(createElement(AiRequestSettingsCard, {
      settings: { backupFolder: "D:\\AI backups", recoveryFolder: null, moveDeleteInList: false },
      busy: false,
      onChange: () => undefined,
      onError: () => undefined
    }));
    expect(html).toContain("Where AI requests go");
    expect(html).toContain("D:\\AI backups");
    expect(html).toContain("Not set yet. AI apps can&#x27;t ask for moves until you choose one.");
    expect(html).toContain("A Windows question (recommended)");
    expect(html).toContain("In Code Hangar&#x27;s request list");
    // No typed path: the folder only comes from Windows' folder picker.
    expect(html).not.toContain('type="text"');
    expect(settings).toContain('api.pickFolder(setting === "backup_folder" ? "Choose the backup folder for AI requests" : "Choose the recovery folder for AI requests")');
    // The desktop asks Windows, with the current and the new folder, before it changes.
    expect(main).toContain("hangar_api::ai_request_folder_question(&state, &setting, &folder)?");
    expect(main).toContain('return Err("Cancelled in Windows. The folder was not changed.".to_string());');
  });

  it("lists private-file permissions with a Stop button, and says when there are none", () => {
    const none = renderToStaticMarkup(createElement(AiPrivateGrantsList, { initial: [] }));
    expect(none).toContain("Private files AI apps may read");
    expect(none).toContain("An AI app that wants to read a private file asks you in Windows first.");
    const some = renderToStaticMarkup(createElement(AiPrivateGrantsList, {
      initial: [
        { id: 1, app: "Claude", path: "C:\\work\\demo", kind: "project", expiresAtMs: 0 },
        { id: 2, app: "Codex", path: "C:\\work\\demo\\.env", kind: "file", expiresAtMs: 0 }
      ]
    }));
    expect(some).toContain("Every private file in C:\\work\\demo, until you close Code Hangar&#x27;s window");
    expect(some).toContain("C:\\work\\demo\\.env, for one read");
    expect(some.match(/>Stop</g)?.length).toBe(2);
    // The card no longer claims adding a folder or a backup is confirmed.
    expect(settings).toContain("Adding a folder and making a backup need no confirmation");
    expect(settings).not.toContain("confirmed in the AI app&apos;s own form");
  });

  it("rehearses the settings without a desktop", async () => {
    const api = createConnectorFixtureApi("fixture", [1]);
    expect(await api.aiRequestSettings()).toEqual({ backupFolder: null, recoveryFolder: null, moveDeleteInList: false });
    expect((await api.setAiRequestFolder("recovery_folder", "D:\\r")).recoveryFolder).toBe("D:\\r");
    expect((await api.setAiMoveDeleteInList(true)).moveDeleteInList).toBe(true);
  });
});
