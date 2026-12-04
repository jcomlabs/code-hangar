import type { AiWalkthroughSection } from "../types";
import { AiMarkdown } from "./AiMarkdown";

export type WalkthroughSectionLabel = Pick<AiWalkthroughSection, "id" | "title" | "startLine" | "endLine">;
export interface WalkthroughAnswerValue {
  text: string;
  sections: WalkthroughSectionLabel[];
}

// Only standalone markers outside fenced examples identify a section. Require
// every sent section exactly once; do not guess from position or a model title.
export function splitWalkthroughAnswer({ text, sections }: WalkthroughAnswerValue) {
  const labels = new Map(sections.map((section) => [section.id, section]));
  const seen = new Set<string>();
  const parts: { section: WalkthroughSectionLabel | null; text: string }[] = [];
  let current: WalkthroughSectionLabel | null = null;
  let lines: string[] = [];
  let fence: { character: string; length: number } | null = null;
  let invalid = sections.length === 0 || labels.size !== sections.length;
  const flush = () => {
    const body = lines.join("\n").trim();
    if (body || current) parts.push({ section: current, text: body });
    lines = [];
  };
  for (const line of text.split(/\r?\n/)) {
    const boundary = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(line);
    if (boundary) {
      if (!fence) fence = { character: boundary[1][0], length: boundary[1].length };
      else if (boundary[1][0] === fence.character && boundary[1].length >= fence.length && !boundary[2].trim()) fence = null;
      lines.push(line);
      continue;
    }
    const marker = !fence && /^ {0,3}\[section:([^\]\s]+)\][ \t]*$/.exec(line);
    if (!marker) { lines.push(line); continue; }
    const section = labels.get(marker[1]);
    if (!section || seen.has(marker[1])) { invalid = true; lines.push(line); continue; }
    flush();
    seen.add(marker[1]);
    current = section;
  }
  flush();
  if (invalid || seen.size !== sections.length || parts.some((part) => part.section && !part.text)) return null;
  return parts;
}

export function WalkthroughAnswer({ answer }: { answer: WalkthroughAnswerValue }) {
  const parts = splitWalkthroughAnswer(answer);
  if (!parts) return <div className="ai-learning-answer">
    <p role="status">The AI didn&apos;t answer part by part as asked, so its whole answer is shown in one piece. Check it against the file before relying on it.</p>
    <AiMarkdown text={answer.text} />
  </div>;
  return <div className="ai-learning-answer">{parts.map((part, index) => <section key={index}>
    {part.section ? <header><h4>{part.section.title}</h4><small>Lines {part.section.startLine}–{part.section.endLine}</small></header> : null}
    <AiMarkdown text={part.text} />
  </section>)}</div>;
}
