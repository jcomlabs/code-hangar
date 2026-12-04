import { useMemo } from "react";
import { renderMarkdownSafe } from "../markdown";

// Loaded on demand: the markdown renderer stays out of the main script until a
// conversation is opened in rendered mode.
export function SessionTurnBody({ content }: { content: string }) {
  const html = useMemo(() => renderMarkdownSafe(content, { localLinks: "inert" }).html, [content]);
  return <div className="session-turn-body markdown-preview session-turn-markdown" dangerouslySetInnerHTML={{ __html: html }} />;
}
