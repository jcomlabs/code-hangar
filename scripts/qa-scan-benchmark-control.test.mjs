import assert from "node:assert/strict";
import { PassThrough } from "node:stream";
import test from "node:test";
import { runControlled } from "./qa-scan-benchmark-control.mjs";

// This child is a protocol double, not native scanner or filesystem evidence.
const peer = String.raw`
  const readline = require('node:readline');
  const identity = {schemaVersion:1, protocolVersion:1, runId:'test-owned-run', pid:process.pid, mode:'smoke'};
  const emit = value => process.stdout.write(JSON.stringify(value)+'\n');
  let done = false;
  const stop = reason => { if(done)return; done=true; emit({...identity,kind:'scanner-only-ab-stopped',outcome:'cancelled',reason,containerCleanup:'verified-removed'}); process.exit(2); };
  emit({...identity,kind:'scanner-only-ab-setup'});
  const ready = {...identity,kind:'scanner-only-ab-ready',startCommand:'start test-owned-run',cancelCommand:'cancel'};
  const input = readline.createInterface({input:process.stdin});
  input.on('line', line => {
    if(line === ready.startCommand) {
      setTimeout(() => { if(done)return; done=true; emit({...identity,kind:'scanner-only-ab-result',allPairsEquivalent:true,containerCleanup:'verified-removed'}); process.exit(0); }, 25);
    } else stop('command');
  });
  input.on('close', () => stop('stdin-eof'));
  setTimeout(() => { if(!done) { emit(ready); EXTRA } }, 10);
`;

function launch({ extra = "", ...options } = {}) {
  const input = options.input ?? new PassThrough();
  const running = runControlled(process.execPath, ["-e", peer.replace("EXTRA", extra)], { ...options, input });
  return { input, running };
}

test("readiness waits for explicit matching start; checks precede forwarding", async () => {
  let input, checked = 0, readyAt = 0;
  const instance = launch({
    verifyReady: () => { checked += 1; },
    verifyStart: () => { checked += 1; },
    onEvent: value => {
      if (value.kind === "scanner-only-ab-ready") {
        readyAt = Date.now();
        setTimeout(() => input.write(`${value.startCommand}\n`), 30);
      }
    },
  });
  input = instance.input;
  const result = await instance.running;
  assert.equal(result.code, 0);
  assert.equal(result.protocolError, null);
  assert.equal(checked, 2);
  assert.ok(Date.now() - readyAt >= 30);
  assert.equal(result.native.kind, "scanner-only-ab-result");
});

for (const [name, command] of [["stale", "start another-run\n"], ["malformed", "anything\n"],
  ["repeated", "start test-owned-run\nstart test-owned-run\n"], ["oversized", "x".repeat(4097)]]) {
  test(`${name} input refuses success and allows owner EOF cancellation`, async () => {
    const input = new PassThrough();
    const { running } = launch({ input, onEvent: value => {
      if (value.kind === "scanner-only-ab-ready") input.write(command);
    } });
    const result = await running;
    assert.equal(result.code, 2);
    assert.ok(result.protocolError);
    assert.equal(result.native.kind, "scanner-only-ab-stopped");
  });
}

test("early authorization is not queued until readiness", async () => {
  const { input, running } = launch();
  input.write("start test-owned-run\n");
  const result = await running;
  assert.equal(result.code, 2);
  assert.match(result.protocolError, /early/);
  assert.equal(result.native.kind, "scanner-only-ab-stopped");
});

for (const phase of ["setup", "ready", "running"]) {
  test(`EOF during ${phase} refuses success`, async () => {
    const input = new PassThrough();
    const { running } = launch({ input, onEvent: value => {
      if (phase === "setup" && value.kind === "scanner-only-ab-setup") input.end();
      if (phase !== "setup" && value.kind === "scanner-only-ab-ready") {
        if (phase === "running") input.write(`${value.startCommand}\n`);
        input.end();
      }
    } });
    const result = await running;
    assert.equal(result.code, 2);
    assert.equal(result.inputEnded, true);
    assert.equal(result.native.kind, "scanner-only-ab-stopped");
  });
}

test("explicit cancel at readiness waits for the stopped outcome", async () => {
  const input = new PassThrough();
  const { running } = launch({ input, onEvent: value => {
    if (value.kind === "scanner-only-ab-ready") input.write("cancel\n");
  } });
  const result = await running;
  assert.equal(result.code, 2);
  assert.equal(result.commandSent, "cancel");
  assert.equal(result.native.kind, "scanner-only-ab-stopped");
});

for (const phase of ["setup", "ready"]) {
  test(`input close without end/error during ${phase} reaches owner EOF`, async () => {
    const input = new PassThrough();
    // Test-double-only watchdog makes the old missing-close regression fail
    // without leaving a child alive. The real owner has no timeout/start bypass.
    const { running } = launch({ input, extra: "setTimeout(() => stop('test-watchdog'), 150);", onEvent: value => {
      if (value.kind === `scanner-only-ab-${phase}`) input.destroy();
    } });
    const result = await running;
    assert.equal(result.code, 2);
    assert.equal(result.native.reason, "stdin-eof", "A watchdog, not EOF, had to release the old blocked owner");
    assert.equal(result.inputEnded, true);
  });
}

test("input close after completion has no remaining owner listener", async () => {
  const input = new PassThrough();
  const { running } = launch({ input, onEvent: value => {
    if (value.kind === "scanner-only-ab-ready") input.write(`${value.startCommand}\n`);
  } });
  const result = await running;
  assert.equal(result.code, 0);
  assert.equal(input.listenerCount("close"), 0);
  input.destroy();
  assert.equal(result.native.kind, "scanner-only-ab-result");
});

test("duplicate readiness and changed source proof cancel the owner", async () => {
  const duplicated = await launch({ extra: "emit(ready);" }).running;
  assert.equal(duplicated.code, 2);
  assert.match(duplicated.protocolError, /Repeated/);
  const input = new PassThrough();
  const changed = await launch({ input, verifyStart: () => { throw new Error("source drift"); },
    onEvent: value => { if (value.kind === "scanner-only-ab-ready") input.write(`${value.startCommand}\n`); },
  }).running;
  assert.equal(changed.code, 2);
  assert.match(changed.protocolError, /source drift/);
});

test("bounded native output does not kill the owner or publish success", async () => {
  const result = await launch({ extra: "process.stdout.write('x'.repeat(2000));", maxOutputBytes: 1500 }).running;
  assert.equal(result.code, 2);
  assert.match(result.protocolError, /exceeded/);
  assert.equal(result.native, null, "No complete bounded terminal event was received");
});
