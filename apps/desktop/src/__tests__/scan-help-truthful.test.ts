// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// A scan also stores the text of eligible project docs so Search inside files
// works (crates/hangar-fs scanned_item_with_body; never private or protected
// files). Help that said a scan reads only names, sizes and dates was untrue.
const source = (file: string) => readFileSync(new URL(`../${file}`, import.meta.url), "utf8") as string;
const FILES = ["BeginnerHelp.tsx", "views/OverviewView.tsx", "views/ProjectCenterView.tsx", "views/SettingsView.tsx"];

describe("what a scan reads", () => {
  it("never claims a scan reads only names, sizes and dates", () => {
    for (const file of FILES) {
      const text = source(file);
      expect(text, file).not.toMatch(/Scanning only reads/);
      expect(text, file).not.toMatch(/reads (the )?names, sizes and dates( of its files)?(,| and|\.) (and )?(changes nothing|never)/);
      expect(text, file).not.toContain("Reading the names, sizes and dates of the files in a project folder. A scan never");
      expect(text, file).not.toContain("names, folders, sizes and dates. It's a list");
      expect(text, file).not.toContain("The list holds names, sizes and dates, not copies");
    }
  });

  it("says project docs' text is read for Search inside files, and that private and protected files are skipped", () => {
    expect(source("BeginnerHelp.tsx").split("the text of its project docs so Search inside files can find them. It skips private and protected files").length).toBe(2);
    expect(source("views/SettingsView.tsx")).toContain("Private and protected files are skipped. A scan never runs or changes your files, and nothing leaves your PC.");
    for (const file of FILES) expect(source(file), file).toContain("text of project docs");
  });

  it("leaves the connected-app permission text alone: that permission really excludes contents", () => {
    expect(source("views/SettingsView.tsx")).toContain("See file and folder names, sizes and dates, but not what's inside the files.");
  });
});

// Only project docs and Markdown files are ever read for their text: the scanner
// reads a body only where should_index_body allows it (is_context_path, or any
// Markdown file outside dependency folders, so its links count), never past MAX_INDEX_BYTES. The Overview counts said
// "Small, non-private text files" were searchable, which a code file never is.
const repository = (file: string) => readFileSync(new URL(`../../../../${file}`, import.meta.url), "utf8") as string;

describe("what Search inside files can match", () => {
  it("says the searchable count is project docs and Markdown files, and names what is left out", () => {
    const overview = source("views/OverviewView.tsx");
    expect(overview).not.toContain("Small, non-private text files");
    expect(overview).not.toContain("such as big, binary or private files");
    expect(overview).toContain('<Metric label="Searchable by content" value={dashboard?.indexedDocuments ?? 0} help="Project docs and Markdown files whose text Search inside files can match. Other files, and ones that are private, protected or over 1 MB, aren’t searched by their text."');
    expect(overview).toContain('<Metric label="Not searchable by content" value={dashboard?.nonIndexedItems ?? 0} help="Files whose text Search inside files can’t match. Only project docs and Markdown files are searched by their text, never private or protected ones, or any over 1 MB."');
  });

  it("rests on the scanner's actual rule, so a change there fails here first", () => {
    expect(repository("crates/hangar-protect/src/lib.rs")).toMatch(/pub fn should_index_body\(path: &str\) -> bool \{[\s\S]*?\(is_context_path\(path\)\s*\|\|\s*\(is_markdown_path\(path\) && !is_heavy_or_protected_container_path\(path\)\)\)\s*&& !is_never_text_path\(path\)\s*&& !is_sensitive_path\(path\)\s*&& protected_level_for_path\(path\)\.is_none\(\)/);
    const scanner = repository("crates/hangar-fs/src/lib.rs");
    expect(scanner).toContain("const MAX_INDEX_BYTES: u64 = 1024 * 1024;");
    expect(scanner).toMatch(/let body_eligible = item_kind == "file"\s*&& should_index_body\(&item\.relative_path\)/);
  });

});
