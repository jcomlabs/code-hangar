export const SOURCE_GUTTER_LINE_LIMIT = 400;

/** CRLF is one separator; LF and legacy CR also define one displayed line.
 * Include the empty final line after a trailing separator, like a text editor. */
export function sourceLineCount(source: string): number {
  let lines = 1;
  for (let index = 0; index < source.length; index += 1) {
    const code = source.charCodeAt(index);
    if (code === 13) {
      lines += 1;
      if (source.charCodeAt(index + 1) === 10) index += 1;
    } else if (code === 10) lines += 1;
  }
  return lines;
}

/** Virtualize labels only. The original source and syntax spans remain intact,
 * so selecting/copying/searching across offscreen lines keeps working normally. */
export function visibleSourceLineLabels(lineCount: number, contentTop: number, viewportHeight: number, lineHeight: number) {
  const height = Number.isFinite(lineHeight) && lineHeight > 0 ? lineHeight : 20;
  const first = Math.max(1, Math.min(lineCount, Math.floor(-contentTop / height) + 1 - 3));
  const last = Math.min(lineCount, first + SOURCE_GUTTER_LINE_LIMIT - 1, Math.max(first, Math.ceil((viewportHeight - contentTop) / height) + 3));
  const labels = Array.from({ length: last - first + 1 }, (_, offset) => String(first + offset)).join("\n");
  return { first, last, offset: (first - 1) * height, labels };
}
