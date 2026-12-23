// Offline validation of release resources. This never selects or qualifies a model.
import { readFileSync, lstatSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { createHash } from "node:crypto";
import { isDeepStrictEqual } from "node:util";
import { fileURLToPath } from "node:url";

const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
export function validatePack(bytes, catalog) {
  if (bytes.length < 13 || bytes.subarray(0, 9).toString() !== "CHMODEL1\n") throw Error("Invalid pack header");
  const length = bytes.readUInt32LE(9);
  if (!length || length > 32768 || 13 + length > bytes.length) throw Error("Invalid manifest length");
  const manifest = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes.subarray(13, 13 + length)));
  if (!catalog.some((allowed) => allowed.profile === "Basic" && isDeepStrictEqual(allowed, manifest))) throw Error("Basic pack is not catalog-authorized");
  let offset = 13 + length;
  const names = new Set();
  for (const file of manifest.files) {
    if (!["model.onnx", "tokenizer.json", "config.json", "LICENSE", "evaluation.json"].includes(file.name) || names.has(file.name)) throw Error("Invalid pack member");
    names.add(file.name);
    if (!Number.isSafeInteger(file.bytes) || file.bytes <= 0 || file.bytes > 700_000_000 || offset + file.bytes > bytes.length) throw Error("Invalid member length");
    if (hash(bytes.subarray(offset, offset + file.bytes)) !== file.sha256) throw Error("Pack member hash mismatch");
    offset += file.bytes;
  }
  if (offset !== bytes.length) throw Error("Trailing pack data");
}

export function validateAssets(root) {
  const expected = ["code-hangar-local-model.exe", "local-runtime/LICENSE", "local-runtime/ThirdPartyNotices.txt", "local-runtime/onnxruntime.dll", "local-runtime/onnxruntime_providers_shared.dll", "model-packs/Basic.chmodel"].sort();
  const files = [];
  function visit(relative = "") {
    const path = join(root, relative);
    const stat = lstatSync(path);
    if (stat.isSymbolicLink()) throw Error("Linked release resources are forbidden");
    if (stat.isDirectory()) for (const entry of readdirSync(path)) visit(relative ? `${relative}/${entry}` : entry);
    else if (stat.isFile()) files.push(relative);
    else throw Error("Non-file release resource");
  }
  visit();
  if (!isDeepStrictEqual(files.sort(), expected)) throw Error("Release resource set differs from the allowlist");
  const runtime = JSON.parse(readFileSync(new URL("./release-inputs/local-runtime.json", import.meta.url), "utf8"));
  for (const [name, sha256] of Object.entries(runtime.files)) {
    if (hash(readFileSync(join(root, "local-runtime", name))) !== sha256) throw Error(`Runtime integrity failed: ${name}`);
  }
  const catalog = JSON.parse(readFileSync(new URL("../crates/hangar-intelligence/resources/catalog.json", import.meta.url), "utf8"));
  validatePack(readFileSync(join(root, "model-packs/Basic.chmodel")), catalog);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  validateAssets(resolve(process.argv[2]));
  console.log("Offline worker/runtime/Basic resources validated; model qualification is a separate gate.");
}
