import { useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent } from "react";
import { sourceLineCount, visibleSourceLineLabels } from "./sourceLineNumbers";
import { SyntaxHighlightedSource } from "./SyntaxHighlightedSource";

export function NumberedSourcePreview({ source, path, onContextMenu }: {
  source: string;
  path: string;
  onContextMenu?: (event: MouseEvent<HTMLElement>) => void;
}) {
  const wrapperRef = useRef<HTMLDivElement>(null);
  const count = useMemo(() => sourceLineCount(source), [source]);
  const [gutter, setGutter] = useState(() => ({
    ...visibleSourceLineLabels(count, 0, 600, 20.15),
    paddingTop: 18, lineHeight: "20.15px", fontSize: "13px", fontFamily: '"Cascadia Code", Consolas, monospace'
  }));

  useLayoutEffect(() => {
    const wrapper = wrapperRef.current;
    const sourceElement = wrapper?.querySelector<HTMLElement>(".source-preview");
    const surface = wrapper?.closest<HTMLElement>(".preview-surface");
    if (!wrapper || !sourceElement || !surface) return;
    let frame = 0;
    const measure = () => {
      frame = 0;
      const style = getComputedStyle(sourceElement);
      const lineHeight = Number.parseFloat(style.lineHeight) || Number.parseFloat(style.fontSize) * 1.55;
      const paddingTop = Number.parseFloat(style.paddingTop);
      const contentTop = sourceElement.getBoundingClientRect().top + paddingTop + Number.parseFloat(style.borderTopWidth) - surface.getBoundingClientRect().top;
      const visible = visibleSourceLineLabels(count, contentTop, surface.clientHeight, lineHeight);
      setGutter((current) => current.first === visible.first && current.last === visible.last && current.paddingTop === paddingTop
        && current.lineHeight === `${lineHeight}px` && current.fontSize === style.fontSize && current.fontFamily === style.fontFamily
        ? current : { ...visible, paddingTop, lineHeight: `${lineHeight}px`, fontSize: style.fontSize, fontFamily: style.fontFamily });
    };
    const schedule = () => { if (!frame) frame = requestAnimationFrame(measure); };
    measure();
    surface.addEventListener("scroll", schedule, { passive: true });
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(schedule);
    observer?.observe(surface);
    observer?.observe(sourceElement);
    window.addEventListener("resize", schedule);
    return () => {
      if (frame) cancelAnimationFrame(frame);
      surface.removeEventListener("scroll", schedule);
      observer?.disconnect();
      window.removeEventListener("resize", schedule);
    };
  }, [count]);

  return <>
    <p className="source-reading-note">Source · {count.toLocaleString()} {count === 1 ? "line" : "lines"}. Line numbers are only for reading. They aren't copied with the text.</p>
    <div ref={wrapperRef} className="numbered-source-preview" style={{ "--source-gutter-width": `${String(count).length + 3}ch`, "--source-line-count": count } as CSSProperties}>
      <span className="source-line-gutter" aria-hidden="true">
        <span className="source-line-labels" data-line-labels={gutter.labels} style={{ top: gutter.paddingTop + gutter.offset, lineHeight: gutter.lineHeight, fontSize: gutter.fontSize, fontFamily: gutter.fontFamily }} />
      </span>
      <SyntaxHighlightedSource source={source} path={path} onContextMenu={onContextMenu} />
    </div>
  </>;
}
