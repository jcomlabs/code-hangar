/** Reveal only the horizontal tab rail. Never move the document or its focus. */
export function activeTabScrollLeft({
  scrollLeft, clientWidth, scrollWidth, viewportLeft, tabLeft, tabRight
}: {
  scrollLeft: number;
  clientWidth: number;
  scrollWidth: number;
  viewportLeft: number;
  tabLeft: number;
  tabRight: number;
}): number {
  if (clientWidth <= 0) return scrollLeft;
  const inset = 4;
  const left = viewportLeft + inset;
  const right = viewportLeft + clientWidth - inset;
  let next = scrollLeft;
  if (tabLeft < left || tabRight - tabLeft > right - left) next += tabLeft - left;
  else if (tabRight > right) next += tabRight - right;
  return Math.max(0, Math.min(Math.max(0, scrollWidth - clientWidth), next));
}
