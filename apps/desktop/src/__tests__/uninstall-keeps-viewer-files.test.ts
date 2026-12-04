import { describe, expect, it } from "vitest";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";

const hook = readFileSync(new URL("../../src-tauri/windows/shell-integration.nsh", import.meta.url), "utf8") as string;

function macro(name: string): string {
  const start = hook.indexOf(`!macro ${name}`);
  expect(start).toBeGreaterThan(-1);
  return hook.slice(start, hook.indexOf("!macroend", start));
}

// Product contract: Viewer's old copies and drafts are the person's
// text. "Delete the application data" in the uninstaller removes
// %APPDATA%\<identifier> as a whole, so they are moved aside first.
describe("uninstalling with 'Delete the application data'", () => {
  it("moves Viewer's old copies and drafts aside before the data folder is removed", () => {
    const pre = macro("NSIS_HOOK_PREUNINSTALL");
    expect(pre).toMatch(/\$\{If\} \$DeleteAppDataCheckboxState = 1\s+!insertmacro CODEHANGAR_MOVE_VIEWER_FILES_ASIDE/);
    // Never on an update, which runs the old uninstaller.
    expect(pre.indexOf("${If} $UpdateMode <> 1")).toBeLessThan(pre.indexOf("CODEHANGAR_MOVE_VIEWER_FILES_ASIDE"));
    const aside = macro("CODEHANGAR_MOVE_VIEWER_FILES_ASIDE");
    expect(aside).toContain('Rename "$APPDATA\\${BUNDLEID}\\old-copies" "$APPDATA\\${BUNDLEID}.viewer-files\\old-copies"');
    expect(aside).toContain('Rename "$APPDATA\\${BUNDLEID}\\viewer-drafts" "$APPDATA\\${BUNDLEID}.viewer-files\\viewer-drafts"');
  });

  it("deletes no application data at all when they can't be moved aside, and says so", () => {
    const aside = macro("CODEHANGAR_MOVE_VIEWER_FILES_ASIDE");
    const failed = aside.slice(aside.lastIndexOf("${If} ${Errors}"));
    expect(failed).toContain("StrCpy $DeleteAppDataCheckboxState 0");
    expect(failed).toContain("won't delete any application data");
    // A folder left by an earlier uninstall is never mixed or replaced.
    expect(aside).toMatch(/FileExists\} "\$APPDATA\\\$\{BUNDLEID\}\.viewer-files\\\*\.\*"\s+; A folder left by an earlier uninstall: never mixed or replaced\.\s+SetErrors/);
  });

  it("puts them back after and tells the person where they are", () => {
    expect(macro("NSIS_HOOK_POSTUNINSTALL")).toContain("!insertmacro CODEHANGAR_PUT_VIEWER_FILES_BACK");
    const back = macro("CODEHANGAR_PUT_VIEWER_FILES_BACK");
    expect(back).toContain('Rename "$APPDATA\\${BUNDLEID}.viewer-files\\old-copies" "$APPDATA\\${BUNDLEID}\\old-copies"');
    expect(back).toContain('Rename "$APPDATA\\${BUNDLEID}.viewer-files\\viewer-drafts" "$APPDATA\\${BUNDLEID}\\viewer-drafts"');
    // Only an empty staging folder is removed.
    expect(back).toMatch(/RMDir "\$APPDATA\\\$\{BUNDLEID\}\.viewer-files"/);
    expect(back).not.toMatch(/RMDir \/r/);
    expect(back).toContain("weren't deleted: they're your text");
    expect(back).toContain("Code Hangar finds them again if you install it later");
  });
});
