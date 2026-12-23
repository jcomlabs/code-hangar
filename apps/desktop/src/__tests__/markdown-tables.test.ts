import { describe, expect, it } from "vitest";
import { parseMarkdownTable, parseTableRow, renderMarkdownTable } from "../markdownTables";
import { renderMarkdownSafe } from "../markdown";

describe("existing Markdown table fidelity", () => {
  it("does not split an escaped pipe or drop the intended last cell", () => {
    expect(parseTableRow("| a\\|b | right |")).toEqual(["a|b", "right"]);
    expect(parseTableRow("| `a\\|b` | value |")).toEqual(["`a|b`", "value"]);
    expect(parseTableRow("left | tail\\|")).toEqual(["left", "tail|"]);
  });

  it("preserves empty cells and unrelated Windows path characters", () => {
    expect(parseTableRow("| a | | c |")).toEqual(["a", "", "c"]);
    expect(parseTableRow("| C:\\local\\file | present |")).toEqual(["C:\\local\\file", "present"]);
    expect(parseTableRow("a \\\\| b")).toEqual(["a \\\\", "b"]);
  });

  it("does not invent table delimiters from escaped pipes alone", () => {
    expect(parseTableRow("left\\|right")).toBeNull();
    expect(parseTableRow("ordinary paragraph")).toBeNull();
  });

  it("requires the same number of header and separator cells", () => {
    expect(parseMarkdownTable(["a | b", "--- | --- | ---", "c | d"], 0)).toBeNull();
    expect(parseMarkdownTable(["a | b | c", "--- | ---", "d | e"], 0)).toBeNull();
    expect(parseMarkdownTable(["a | b", "- - - | ---"], 0)).toBeNull();
  });

  it("retains left, center, right and unspecified alignments", () => {
    const table = parseMarkdownTable(["a | b | c | d", ":--- | :---: | ---: | ---", "1 | 2 | 3 | 4"], 0)!;
    expect(table.alignments).toEqual(["left", "center", "right", null]);
    const html = renderMarkdownTable(table, (text) => text);
    expect(html).toContain('<th style="text-align: left">a</th>');
    expect(html).toContain('<th style="text-align: center">b</th>');
    expect(html).toContain('<td style="text-align: right">3</td>');
    expect(html).toContain("<td>4</td>");
  });

  it("keeps the existing missing-cell fill and excess-cell truncation", () => {
    const table = parseMarkdownTable(["a | b | c", "--- | --- | ---", "1 | 2", "3 | 4 | 5 | extra", "", "after"], 0)!;
    expect(table.endIndex).toBe(3);
    const html = renderMarkdownTable(table, (text) => text);
    expect(html).toContain("<tr><td>1</td><td>2</td><td></td></tr>");
    expect(html).toContain("<tr><td>3</td><td>4</td><td>5</td></tr>");
    expect(html).not.toContain("extra");
  });

  it("uses the normal safe inline renderer for real cell contents", () => {
    const source = '| Name | Value |\n| :--- | ---: |\n| a\\|b | **right** |\n| <script>x</script> | [remote](https://example.invalid) |';
    const rendered = renderMarkdownSafe(source);
    expect(rendered.html).toContain('<td style="text-align: left">a|b</td>');
    expect(rendered.html).toContain('<td style="text-align: right"><strong>right</strong></td>');
    expect(rendered.html).toContain("&lt;script&gt;");
    expect(rendered.html).not.toContain("<script>");
    expect(rendered.html).toContain("preview-remote-link");
    expect(rendered.html).not.toContain('href="https://');
  });

  it("does not let a small file grow into millions of empty cells", () => {
    const columns = Array.from({ length: 3_000 }, () => "a").join("|");
    const lines = [`|${columns}|`, `|${columns.replaceAll("a", "-")}|`, ...Array.from({ length: 3_000 }, () => "|x|y|")];
    const html = renderMarkdownTable(parseMarkdownTable(lines, 0)!, (text) => text);
    expect(html.length).toBeLessThan(400_000);
    expect(html.match(/<td>x<\/td>/g)).toHaveLength(3_000);
  });
});
