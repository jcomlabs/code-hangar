/** How Explorer compares paths: lower case, backslashes, no `\\?\` prefix, no trailing separator. */
export function explorerPathKey(path: string): string {
  return path.replace(/^\\\\\?\\/, "").replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
}
