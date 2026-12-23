import { beforeEach, describe, expect, it, vi } from "vitest";
import { EXPLORER_PLACE, lastFolder, loadRememberedFolders, rememberFolder, rememberedFoldersLoaded, rememberedFoldersSaved, resetRememberedFolders } from "../rememberedFolders";
import appSource from "../App.tsx?raw";
import explorerSource from "../views/ExplorerView.tsx?raw";
import foldersSource from "../rememberedFolders.ts?raw";


describe("each folder picker opens where it was last used", () => {
  beforeEach(() => resetRememberedFolders());

  it("keeps the backup and recovery folders apart, in the encrypted list", async () => {
    const save = vi.fn(async (_json: string) => undefined);
    await loadRememberedFolders({ read: async () => "{}", save }, null);
    rememberFolder("Choose a folder for the backup", "D:\\backups");
    rememberFolder("Choose a recovery folder", "C:\\recovery");
    expect(lastFolder("Choose a folder for the backup")).toBe("D:\\backups");
    expect(lastFolder("Choose a recovery folder")).toBe("C:\\recovery");
    expect(lastFolder("Choose a folder or drive to search for projects")).toBeUndefined();
    await rememberedFoldersSaved();
    expect(JSON.parse(save.mock.calls.at(-1)![0])).toEqual({
      "Choose a folder for the backup": "D:\\backups",
      "Choose a recovery folder": "C:\\recovery"
    });
  });

  it("keeps what was used while the list was still opening", async () => {
    const save = vi.fn(async (_json: string) => undefined);
    rememberFolder(EXPLORER_PLACE, "D:\\new");
    let settled = false;
    void rememberedFoldersLoaded().then(() => { settled = true; });
    await Promise.resolve();
    expect(settled).toBe(false);
    await loadRememberedFolders({ read: async () => JSON.stringify({ [EXPLORER_PLACE]: "D:\\old", backup: "D:\\backups" }), save }, null);
    await rememberedFoldersLoaded();
    expect(lastFolder(EXPLORER_PLACE)).toBe("D:\\new");
    expect(lastFolder("backup")).toBe("D:\\backups");
    await rememberedFoldersSaved();
    expect(JSON.parse(save.mock.calls.at(-1)![0])).toEqual({ [EXPLORER_PLACE]: "D:\\new", backup: "D:\\backups" });
  });

  it("falls back to Windows' own folder when they can't be read or saved", async () => {
    await loadRememberedFolders({ read: async () => { throw new Error("denied"); }, save: async () => { throw new Error("denied"); } }, null);
    expect(lastFolder("Choose a recovery folder")).toBeUndefined();
    rememberFolder("Choose a recovery folder", "C:\\recovery");
    await expect(rememberedFoldersSaved()).resolves.toBeUndefined();
    resetRememberedFolders();
    await loadRememberedFolders({ read: async () => "not json", save: async () => undefined }, null);
    expect(lastFolder("Choose a recovery folder")).toBeUndefined();
  });

  it("erases the copies earlier versions kept unencrypted, and never writes there", async () => {
    const removeItem = vi.fn();
    await loadRememberedFolders({ read: async () => "{}", save: async () => undefined }, { removeItem });
    expect(removeItem.mock.calls.flat()).toEqual(["codehangar:picked-folders", "codehangar.explorer.path"]);
    expect(foldersSource).not.toContain("setItem");
    expect(explorerSource).not.toContain("localStorage");
  });

  it("names a place without the project's name", () => {
    expect(appSource).toContain("api.pickFolder(`Where is ${project.name} now?`, \"moved project\")");
  });
});
