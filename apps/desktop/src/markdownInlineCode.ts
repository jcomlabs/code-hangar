/** Index complete delimiter runs once. Searching unmatched code spans must not
 * rescan the remainder of a long transcript for every backtick. */
export function inlineCodeDelimiters(input: string): Map<number, number[]> {
  const runs = new Map<number, number[]>();
  let index = input.indexOf("`");
  while (index !== -1) {
    let end = index + 1;
    while (input[end] === "`") end += 1;
    const length = end - index;
    const positions = runs.get(length) ?? [];
    positions.push(index);
    runs.set(length, positions);
    index = input.indexOf("`", end);
  }
  return runs;
}

export function inlineCodeSpan(input: string, index: number, runs: Map<number, number[]>): { body: string | null; end: number } {
  let contentStart = index + 1;
  while (input[contentStart] === "`") contentStart += 1;
  const length = contentStart - index;
  const positions = runs.get(length) ?? [];
  let low = 0;
  let high = positions.length;
  while (low < high) {
    const middle = (low + high) >>> 1;
    if (positions[middle] <= index) low = middle + 1;
    else high = middle;
  }
  const closing = positions[low];
  if (closing === undefined) return { body: null, end: contentStart };
  let body = input.slice(contentStart, closing).replace(/\r\n|\r|\n/g, " ");
  if (body.startsWith(" ") && body.endsWith(" ") && /[^ ]/.test(body)) body = body.slice(1, -1);
  return { body, end: closing + length };
}
