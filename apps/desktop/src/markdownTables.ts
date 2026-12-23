export type TableAlignment = "left" | "center" | "right" | null;

export interface MarkdownTable {
  header: string[];
  rows: string[][];
  alignments: TableAlignment[];
  endIndex: number;
}

/** Split only real delimiters. A backslash-escaped pipe belongs to the cell,
 * including when that cell contains an inline code span. Other text is left to
 * the existing inline renderer; this helper never emits user-supplied HTML. */
export function parseTableRow(line: string): string[] | null {
  const text = line.trim();
  const cells: string[] = [];
  let cell = "";
  let delimiters = 0;
  for (let index = 0; index < text.length; index += 1) {
    if (text[index] === "\\") {
      let end = index;
      while (text[end] === "\\") end += 1;
      const count = end - index;
      if (text[end] === "|" && count % 2 === 1) {
        cell += text.slice(index, end - 1) + "|";
        index = end;
      } else {
        cell += text.slice(index, end);
        index = end - 1;
      }
    } else if (text[index] === "|") {
      cells.push(cell.trim());
      cell = "";
      delimiters += 1;
    } else {
      cell += text[index];
    }
  }
  if (!delimiters) return null;
  cells.push(cell.trim());
  if (text.startsWith("|")) cells.shift();
  // A terminal escaped pipe is content, not a closing delimiter.
  if (cells.at(-1) === "" && text.endsWith("|")) cells.pop();
  return cells.length >= 2 ? cells : null;
}

export function parseMarkdownTable(lines: string[], startIndex: number): MarkdownTable | null {
  const header = parseTableRow(lines[startIndex]);
  const separator = parseTableRow(lines[startIndex + 1] ?? "");
  if (!header || !separator || header.length !== separator.length
    // One hyphen is enough. GFM says "one or more", and pulldown-cmark — the
    // renderer that draws every PROJECT file — agrees, so demanding three here
    // meant the same table drew as a table in a file and as a row of raw pipes
    // in an AI answer or a session transcript. Two readers of one document
    // disagreeing about what a table is, is worse than either rule alone.
    || !separator.every((cell) => /^:?-+:?$/.test(cell))) return null;
  const alignments: TableAlignment[] = separator.map((cell) => cell.startsWith(":")
    ? cell.endsWith(":") ? "center" : "left"
    : cell.endsWith(":") ? "right" : null);
  const rows: string[][] = [];
  let endIndex = startIndex + 1;
  for (let index = startIndex + 2; index < lines.length; index += 1) {
    const row = parseTableRow(lines[index]);
    if (!row) break;
    rows.push(row);
    endIndex = index;
  }
  return { header, rows, alignments, endIndex };
}

/** How many empty cells one table's short rows are filled up with. */
const MAX_FILLED_CELLS = 10_000;

export function renderMarkdownTable(table: MarkdownTable, renderCell: (text: string) => string): string {
  const cellHtml = (tag: "th" | "td", text: string, index: number) => {
    const alignment = table.alignments[index];
    const style = alignment ? ` style="text-align: ${alignment}"` : "";
    return `<${tag}${style}>${renderCell(text)}</${tag}>`;
  };
  const headerHtml = table.header.map((cell, index) => cellHtml("th", cell, index)).join("");
  let filled = 0;
  const bodyHtml = table.rows.map((row) => {
    const cells = table.header.slice(0, row.length).map((_, index) => cellHtml("td", row[index], index));
    // A short row gets empty cells, up to a limit: a small file with thousands of columns
    // and of short rows must not turn into gigabytes of them. A row left short still shows.
    for (let index = row.length; index < table.header.length && filled < MAX_FILLED_CELLS; index += 1) {
      cells.push(cellHtml("td", "", index));
      filled += 1;
    }
    return `<tr>${cells.join("")}</tr>`;
  }).join("");
  return `<table><thead><tr>${headerHtml}</tr></thead><tbody>${bodyHtml}</tbody></table>`;
}
