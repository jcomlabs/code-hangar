// Bounded text views for publication checks. These decoders interpret only
// explicit syntax that a renderer or common data parser can turn into text.
// Every caller still scans the original bytes as a separate view.
const WINDOW = 1024 * 1024;
const OVERLAP = 16 * 1024;
const MAX_REPLACEMENTS = 200_000;
const namedEntities = new Map([
  ["amp", "&"], ["apos", "'"], ["colon", ":"], ["commat", "@"],
  ["equals", "="], ["gt", ">"], ["lt", "<"], ["lowbar", "_"],
  ["newline", "\n"], ["num", "#"], ["percnt", "%"],
  ["period", "."], ["quot", '"'], ["sol", "/"], ["tab", "\t"],
]);

export function* publicationTextViews(value) {
  const text = String(value);
  if (text.length === 0) return;
  for (let offset = 0; offset < text.length; offset += WINDOW - OVERLAP) {
    let current = text.slice(offset, offset + WINDOW);
    yield current;
    for (let pass = 0; pass < 2; pass += 1) {
      const next = decodeScriptEscapes(decodeHtmlEntities(decodePercentRuns(current)));
      if (next === current) break;
      if (next.length > WINDOW) throw new Error("Publication text normalization exceeded its bound.");
      yield next;
      current = next;
    }
  }
}

export function decodeHtmlEntities(value) {
  let count = 0;
  return String(value).replace(/&(?:#(?:x([0-9a-f]{1,8})|([0-9]{1,10}))|([a-z][a-z0-9]{0,15}));?/giu,
    (entity, hex, decimal, name) => {
      if (++count > MAX_REPLACEMENTS) throw new Error("Too many HTML entities in publication text.");
      if (hex || decimal) {
        const point = Number.parseInt(hex || decimal, hex ? 16 : 10);
        return point > 0 && point <= 0x10ffff && !(point >= 0xd800 && point <= 0xdfff)
          ? String.fromCodePoint(point) : "\uFFFD";
      }
      return namedEntities.get(String(name).toLowerCase()) ?? entity;
    });
}

export function decodePercentRuns(value) {
  let count = 0;
  return String(value).replace(/(?:%[0-9a-f]{2})+/giu, (encoded) => {
    if (++count > MAX_REPLACEMENTS) throw new Error("Too many percent escapes in publication text.");
    try { return decodeURIComponent(encoded); } catch { return "\uFFFD"; }
  });
}

export function decodeScriptEscapes(value) {
  let count = 0;
  return String(value).replace(/\\u([0-9a-f]{4})(?:\\u([0-9a-f]{4}))?|\\x([0-9a-f]{2})/giu,
    (escape, first, second, byte) => {
      if (++count > MAX_REPLACEMENTS) throw new Error("Too many script escapes in publication text.");
      if (byte) return String.fromCharCode(Number.parseInt(byte, 16));
      const lead = Number.parseInt(first, 16);
      if (!second) return lead >= 0xd800 && lead <= 0xdfff ? "\uFFFD" : String.fromCharCode(lead);
      const trail = Number.parseInt(second, 16);
      if (lead >= 0xd800 && lead <= 0xdbff && trail >= 0xdc00 && trail <= 0xdfff) {
        return String.fromCodePoint(0x10000 + ((lead - 0xd800) << 10) + trail - 0xdc00);
      }
      const left = lead >= 0xd800 && lead <= 0xdfff ? "\uFFFD" : String.fromCharCode(lead);
      const right = trail >= 0xd800 && trail <= 0xdfff ? "\uFFFD" : String.fromCharCode(trail);
      return left + right;
    });
}
