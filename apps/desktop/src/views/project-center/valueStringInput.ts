import { countLineEndings, preserveDraftLineEndings } from "../../fileDrafts";

export interface ValueInputSnapshot {
  draft: string;
  domValue: string;
  start: number;
  end: number;
  inputType: string;
  data: string | null;
  composing: boolean;
}

export function normalizeValueInput(text: string) {
  return text.replace(/\r\n|\r/g, "\n");
}

export function hasMixedValueLineEndings(text: string) {
  return Object.values(countLineEndings(text)).filter((count) => count > 0).length > 1;
}

// Textarea offsets are UTF-16 offsets after CRLF/CR -> LF normalization. Map
// selected boundaries, never align equal-looking lines or guess a surviving CR.
function sourceOffset(text: string, domOffset: number) {
  let offset = 0;
  for (let visible = 0; visible < domOffset; visible += 1) {
    offset += text[offset] === "\r" && text[offset + 1] === "\n" ? 2 : 1;
  }
  return offset;
}

export function applyValueStringInput(draft: string, baseline: string, domValue: string, before: ValueInputSnapshot | null):
  { accepted: true; text: string } | { accepted: false; text: string; message: string } {
  const refuse = () => ({
    accepted: false as const,
    text: draft,
    message: "Code Hangar couldn't keep this text's exact line breaks, so your text stays as it was. Select the text and type again, or check it in Source. Undo, redo and input methods that compose characters (for example for Japanese) don't work in this field."
  });
  const previous = normalizeValueInput(draft);
  if (domValue === previous) return { accepted: true, text: draft };
  if (!hasMixedValueLineEndings(baseline) && !hasMixedValueLineEndings(draft)) {
    // This is a string value, not a file: do not preserve/reinsert a BOM.
    return { accepted: true, text: preserveDraftLineEndings(domValue, baseline) };
  }
  if (!before || before.draft !== draft || before.domValue !== previous || before.composing
    || !Number.isInteger(before.start) || !Number.isInteger(before.end)
    || before.start < 0 || before.end < before.start || before.end > previous.length
    || normalizeValueInput(domValue) !== domValue) return refuse();

  let { start, end } = before;
  let inserted: string;
  const insertion = ["insertText", "insertLineBreak", "insertParagraph", "insertFromPaste", "insertFromDrop", "insertReplacementText"].includes(before.inputType);
  const deletion = /^delete(?:Content|Word|SoftLine|HardLine)(?:Backward|Forward)$/.test(before.inputType)
    || before.inputType === "deleteByCut";
  if (insertion) {
    const insertedLength = domValue.length - previous.length + end - start;
    if (insertedLength < 0) return refuse();
    const visibleInsertion = domValue.slice(start, start + insertedLength);
    if (before.inputType === "insertLineBreak" || before.inputType === "insertParagraph") {
      inserted = "\n";
    } else if (before.data !== null) {
      inserted = before.data;
    } else {
      // Without paste/drop payload, a normalized newline cannot prove what was
      // pasted. An ordinary typed newline uses the explicit LF branch above.
      if (visibleInsertion.includes("\n")) return refuse();
      inserted = visibleInsertion;
    }
    if (normalizeValueInput(inserted) !== visibleInsertion) return refuse();
  } else if (deletion) {
    if (start === end) {
      const removed = previous.length - domValue.length;
      if (removed <= 0) return refuse();
      if (before.inputType.endsWith("Backward")) start -= removed;
      else if (before.inputType.endsWith("Forward")) end += removed;
      else return refuse();
    }
    inserted = "";
  } else return refuse();

  if (start < 0 || end > previous.length
    || previous.slice(0, start) + normalizeValueInput(inserted) + previous.slice(end) !== domValue) return refuse();
  const text = draft.slice(0, sourceOffset(draft, start)) + inserted + draft.slice(sourceOffset(draft, end));
  return normalizeValueInput(text) === domValue ? { accepted: true, text } : refuse();
}
