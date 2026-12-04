export interface MarkdownOutlineEntry {
  id: string;
  text: string;
  level: number;
}

/** Stable, readable anchors compatible with ordinary Markdown heading links.
 * Duplicate headings get distinct suffixes, including collisions with a heading
 * whose actual name already ends in a number. No HTML or URL is produced here. */
export function markdownHeadingAnchors(
  headings: readonly { text: string; level: number }[],
  occupiedIds: readonly string[] = []
): MarkdownOutlineEntry[] {
  const used = new Set(occupiedIds);
  const nextSuffix = new Map<string, number>();
  return headings.map(({ text, level }) => {
    const base = text.trim().toLocaleLowerCase()
      .replace(/[\p{P}\p{S}]/gu, (character) => character === "-" || character === "_" ? character : "")
      .replace(/\s/g, "-") || "section";
    // The used set only grows: a repeated heading can continue after its last
    // suffix instead of rechecking every earlier duplicate on the UI thread.
    let suffix = nextSuffix.get(base) ?? 0;
    let id = suffix === 0 ? base : `${base}-${suffix}`;
    while (used.has(id)) id = `${base}-${++suffix}`;
    nextSuffix.set(base, suffix + 1);
    used.add(id);
    return { id, text: text.trim() || "Untitled section", level };
  });
}

export function markdownDocumentLink(target: string): { path: string; fragment: string | null } {
  const normalized = target.trim();
  const hash = normalized.indexOf("#");
  if (hash < 0) return { path: normalized, fragment: null };
  const encoded = normalized.slice(hash + 1);
  let fragment = encoded;
  try {
    fragment = decodeURIComponent(encoded);
  } catch {
    // An invalid URI escape remains literal; it must not break navigation.
  }
  return { path: normalized.slice(0, hash), fragment };
}

/** Only already-rendered, sanitized document content is inspected. The reader
 * never resolves paths, loads bodies or expands the backend preview boundary. */
export function prepareMarkdownOutline(root: HTMLElement): MarkdownOutlineEntry[] {
  const headings = Array.from(root.querySelectorAll<HTMLElement>("h1, h2, h3, h4, h5, h6"));
  const headingElements = new Set(headings);
  const occupied = Array.from(root.querySelectorAll<HTMLElement>("[id]"))
    .filter((element) => !headingElements.has(element))
    .map((element) => element.id);
  const outline = markdownHeadingAnchors(headings.map((heading) => ({
    text: heading.textContent ?? "",
    level: Number(heading.tagName.slice(1))
  })), occupied);
  headings.forEach((heading, index) => {
    heading.id = outline[index].id;
    heading.tabIndex = -1;
  });
  return outline;
}

export function scrollToMarkdownFragment(root: HTMLElement, fragment: string): boolean {
  // The project outline already prepared its headings. A standalone Viewer
  // document has no outline, so assign the same IDs on its first section jump.
  if (fragment && root.querySelector(":is(h1, h2, h3, h4, h5, h6):not([id])")) {
    prepareMarkdownOutline(root);
  }
  const destination = fragment === ""
    ? root
    : Array.from(root.querySelectorAll<HTMLElement>("[id]"))
      .find((element) => element.id === fragment);
  if (!destination) return false;
  destination.scrollIntoView({ block: "start" });
  destination.tabIndex = -1;
  destination.focus({ preventScroll: true });
  return true;
}
