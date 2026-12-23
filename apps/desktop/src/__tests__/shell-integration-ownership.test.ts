import { describe, expect, it } from "vitest";
import runtime from "../../src-tauri/src/windows_shell.rs?raw";
import installer from "../../src-tauri/windows/shell-integration.nsh?raw";

describe("Windows shell integration ownership", () => {
  it("serialises the app and installer with the same per-session mutex", () => {
    const name = "Local\\JCOMLabs.CodeHangar.ShellIntegration.v1";
    expect(runtime.replaceAll("\\\\", "\\")).toContain(name);
    expect(installer).toContain(name);
    expect(installer).toContain("WaitForSingleObject");
  });

  it("never recursively removes a shared shell tree", () => {
    expect(runtime).not.toContain("delete_subkey_all");
    expect(installer).not.toMatch(/^\s*DeleteRegKey HKCU/mu);
    expect(installer).toContain("DeleteRegKey /ifempty HKCU");
  });

  it("leaves another edition and unowned artifacts untouched", () => {
    expect(runtime).toContain("assert_shell_owner_or_vacant");
    expect(installer).toContain("Another installed Code Hangar owns");
    expect(installer).toContain("have no verifiable owner");
  });
});
