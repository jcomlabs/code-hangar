import assert from "node:assert/strict";
import test from "node:test";
import { extractSyntheticCases } from "./qa-markdown-native.mjs";

test("extracts decoded source literals without executing the TS module", () => {
  const source = 'throw new Error("must never execute"); export const MARKDOWN_FIDELITY_CORPUS = [{ id: "one", source: "Olá\\nC:\\\\sample", browser: {} }];';
  assert.deepEqual(extractSyntheticCases(source, 1), [{ id: "one", source: "Olá\nC:\\sample" }]);
});

test("rejects calls, interpolations and spread instead of evaluating them", () => {
  for (const expression of ['loadPrivateFile()', '`hello ${read()}`']) {
    assert.throws(() => extractSyntheticCases(`const MARKDOWN_FIDELITY_CORPUS = [{ id: "one", source: ${expression} }];`, 1), /string literal/);
  }
  assert.throws(() => extractSyntheticCases('const MARKDOWN_FIDELITY_CORPUS = [{ ...other, id: "one", source: "test" }];', 1), /spread/);
});

test("requires the reviewed case count and unique identifiers", () => {
  const sample = '{id:"one", source:"test"}';
  assert.throws(() => extractSyntheticCases(`const MARKDOWN_FIDELITY_CORPUS = [${sample}];`), /Corpus changed/);
  assert.throws(() => extractSyntheticCases(`const MARKDOWN_FIDELITY_CORPUS = [${sample},${sample}];`, 2), /unique/);
});

test("bounds individual synthetic input and rejects syntax recovery", () => {
  assert.throws(() => extractSyntheticCases(`const MARKDOWN_FIDELITY_CORPUS = [{id:"large",source:"${"x".repeat(8193)}"}];`, 1), /too large/);
  assert.throws(() => extractSyntheticCases('const MARKDOWN_FIDELITY_CORPUS = [{id:"broken",source:', 1), /parse without recovery/);
});
