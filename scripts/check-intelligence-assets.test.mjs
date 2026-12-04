import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { validatePack } from "./check-intelligence-assets.mjs";

const body = Buffer.from("synthetic model bytes");
const manifest = { profile: "Basic", files: [{ name: "model.onnx", bytes: body.length, sha256: createHash("sha256").update(body).digest("hex") }] };
function pack(value = manifest, data = body) {
  const json = Buffer.from(JSON.stringify(value));
  const header = Buffer.alloc(13);
  header.write("CHMODEL1\n"); header.writeUInt32LE(json.length, 9);
  return Buffer.concat([header, json, data]);
}
test("exact data-only catalog pack accepted without claiming qualification", () => {
  assert.doesNotThrow(() => validatePack(pack(), [manifest]));
});
test("corruption, truncation, trailing bytes and substituted manifests are rejected", () => {
  const changed = pack(); changed[changed.length - 1] ^= 1;
  for (const bytes of [changed, pack().subarray(0, -1), Buffer.concat([pack(), body]), pack({ ...manifest, profile: "Extended" })]) {
    assert.throws(() => validatePack(bytes, [manifest]));
  }
});
test("even an erroneous catalog cannot authorize executable or traversal members", () => {
  for (const name of ["../model.onnx", "helper.exe", "MODEL.ONNX", "sub/model.onnx"]) {
    const hostile = { ...manifest, files: [{ ...manifest.files[0], name }] };
    assert.throws(() => validatePack(pack(hostile), [hostile]), /Invalid pack member/);
  }
});
