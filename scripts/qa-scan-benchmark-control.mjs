/** QA-only NDJSON/stdin relay. It never authorizes measurement automatically. */
import assert from "node:assert/strict";
import { spawn } from "node:child_process";

const MAX_COMMAND_BYTES = 4096;
const MAX_OUTPUT_BYTES = 64 * 1024 * 1024;

export function runControlled(executable, args, {
  cwd, env, input = process.stdin, onEvent = () => {}, verifyReady = () => {}, verifyStart = () => {},
  maxOutputBytes = MAX_OUTPUT_BYTES,
} = {}) {
  assert.ok(maxOutputBytes > 0 && maxOutputBytes <= MAX_OUTPUT_BYTES);
  return new Promise((resolve, reject) => {
    let child;
    try {
      child = spawn(executable, args, { cwd, env, windowsHide: true, stdio: ["pipe", "pipe", "pipe"] });
    } catch (error) {
      reject(error);
      return;
    }
    let phase = "setup", setup = null, ready = null, native = null;
    let output = "", outputBytes = 0, inputBuffer = "", stderr = "", protocolError = null;
    let inputEnded = false, commandSent = null;
    const refuse = (error) => {
      protocolError ??= String(error?.message ?? error);
      // EOF is an explicit native cancellation path. Wait for the owner to
      // clean up and exit; never kill the process or delete its directories.
      child.stdin.end();
    };
    const identity = (event) => {
      assert.equal(event.schemaVersion, 1);
      assert.equal(event.protocolVersion, 1);
      assert.match(event.runId, /^[A-Za-z0-9_-]{1,128}$/);
      assert.ok(Number.isInteger(event.pid) && event.pid > 0);
      assert.ok(["smoke", "measure"].includes(event.mode));
    };
    const event = (value) => {
      if (value.kind === "scanner-only-ab-setup") {
        identity(value);
        assert.equal(phase, "setup");
        assert.equal(setup, null, "Native setup may only be emitted once");
        setup = value;
      } else if (value.kind === "scanner-only-ab-ready") {
        identity(value);
        assert.ok(setup, "Native readiness requires a setup identity");
        assert.equal(phase, "setup", "Repeated or late readiness is refused");
        assert.equal(ready, null);
        assert.equal(value.runId, setup.runId);
        assert.equal(value.pid, setup.pid);
        assert.equal(value.mode, setup.mode);
        assert.equal(value.startCommand, `start ${value.runId}`);
        assert.equal(value.cancelCommand, "cancel");
        verifyReady(value);
        ready = value;
        phase = "ready";
      } else if (["scanner-only-ab-result", "scanner-only-ab-stopped"].includes(value.kind)) {
        assert.equal(native, null, "Native terminal outcome may only be emitted once");
        assert.equal(value.schemaVersion, 1);
        assert.equal(value.runId, setup?.runId);
        if (value.kind === "scanner-only-ab-result") {
          assert.equal(phase, "running", "A result without explicit start is refused");
          assert.equal(protocolError, null);
          assert.equal(inputEnded, false, "EOF before completion cannot publish success");
          assert.equal(value.mode, ready.mode);
          assert.equal(value.protocolVersion, 1);
          assert.equal(value.allPairsEquivalent, true);
          assert.equal(value.containerCleanup, "verified-removed");
        }
        native = value;
        phase = "finished";
      } else {
        throw new Error("Unexpected native protocol event");
      }
      onEvent(value);
    };
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      outputBytes += Buffer.byteLength(chunk);
      if (outputBytes > maxOutputBytes) {
        refuse("Native output exceeded its bound");
        return;
      }
      output += chunk;
      let newline;
      while ((newline = output.indexOf("\n")) >= 0) {
        const line = output.slice(0, newline);
        output = output.slice(newline + 1);
        try { event(JSON.parse(line)); } catch (error) { refuse(error); }
      }
    });
    child.stderr.setEncoding("utf8");
    child.stderr.on("data", (chunk) => { stderr = (stderr + chunk).slice(0, 64 * 1024); });
    child.stdin.on("error", (error) => {
      if (error.code !== "EPIPE" && error.code !== "ERR_STREAM_DESTROYED") refuse(error);
    });
    child.on("error", refuse);

    const onInput = (chunk) => {
      if (phase === "finished" || protocolError) return;
      const text = String(chunk);
      if (Buffer.byteLength(inputBuffer) + Buffer.byteLength(text) > MAX_COMMAND_BYTES) {
        refuse("Control input exceeded its bound");
        return;
      }
      inputBuffer += text;
      let newline;
      while ((newline = inputBuffer.indexOf("\n")) >= 0) {
        const line = inputBuffer.slice(0, newline).replace(/\r$/, "");
        inputBuffer = inputBuffer.slice(newline + 1);
        if (protocolError) continue;
        if (line === "cancel") {
          commandSent = "cancel";
          child.stdin.end("cancel\n");
          phase = "cancelling";
        } else if (phase === "ready" && line === ready.startCommand) {
          try {
            verifyStart(ready);
            commandSent = line;
            phase = "running";
            child.stdin.write(`${line}\n`);
          } catch (error) { refuse(error); }
        } else {
          refuse("Invalid, stale, early or repeated start command");
        }
      }
    };
    const onEnd = () => {
      if (phase !== "finished" && !inputEnded) {
        inputEnded = true;
        child.stdin.end();
      }
    };
    const onInputError = (error) => refuse(error);
    input.setEncoding("utf8");
    input.on("data", onInput);
    input.on("end", onEnd);
    input.on("close", onEnd);
    input.on("error", onInputError);
    if (input.readableEnded || input.destroyed) onEnd();
    child.once("close", (code, signal) => {
      input.off("data", onInput);
      input.off("end", onEnd);
      input.off("close", onEnd);
      input.off("error", onInputError);
      input.pause();
      if (output.trim()) protocolError ??= "Unterminated native protocol event";
      if (!native) protocolError ??= "Native process ended without a verified terminal outcome";
      resolve({ setup, ready, native, code, signal, stderr, protocolError, inputEnded, commandSent });
    });
  });
}
