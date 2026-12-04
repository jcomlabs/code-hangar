import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { lastPickedFolder, rememberPickedFolder } from "../pickedFolders";

// The tests run without a DOM: a small in-memory localStorage stands in for it.
function memoryStorage() {
  const values = new Map<string, string>();
  return {
    getItem: vi.fn((key: string) => values.get(key) ?? null),
    setItem: vi.fn((key: string, value: string) => { values.set(key, value); }),
    clear: () => values.clear()
  };
}

describe("each folder picker opens where it was last used", () => {
  let storage: ReturnType<typeof memoryStorage>;
  beforeEach(() => {
    storage = memoryStorage();
    vi.stubGlobal("window", { localStorage: storage });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("keeps the backup and recovery folders apart", () => {
    rememberPickedFolder("Choose a folder for the backup", "D:\\backups");
    rememberPickedFolder("Choose a recovery folder", "C:\\recovery");
    expect(lastPickedFolder("Choose a folder for the backup")).toBe("D:\\backups");
    expect(lastPickedFolder("Choose a recovery folder")).toBe("C:\\recovery");
    expect(lastPickedFolder("Choose a folder or drive to search for projects")).toBeUndefined();
  });

  it("falls back to Windows' own folder when storage is refused or unreadable", () => {
    storage.setItem("codehangar:picked-folders", "not json");
    expect(lastPickedFolder("Choose a recovery folder")).toBeUndefined();
    storage.setItem.mockImplementation(() => { throw new Error("denied"); });
    expect(() => rememberPickedFolder("Choose a recovery folder", "C:\\recovery")).not.toThrow();
    storage.getItem.mockImplementation(() => { throw new Error("denied"); });
    expect(lastPickedFolder("Choose a recovery folder")).toBeUndefined();
  });
});
