import { test } from "node:test";
import assert from "node:assert/strict";

import { untilGate } from "./frames.mjs";

test("until: frames before arming never count", () => {
  let busy = false;
  const gate = untilGate(() => !busy);
  gate.see(0);
  assert.equal(gate.met, null, "held before --during ran, which does not count");
  busy = true;
  gate.arm();
  gate.see(16);
  assert.equal(gate.met, null);
  busy = false;
  gate.see(33);
  assert.equal(gate.met, 33);
});

test("until: a throwing expression ends the wait with its error", async () => {
  const gate = untilGate(() => {
    throw new Error("no such thing");
  });
  gate.arm();
  const waiting = gate.done(1000);
  gate.see(16);
  await assert.rejects(waiting, /no such thing/);
  await assert.rejects(gate.done(1000), /no such thing/);
});

test("until: done resolves once it holds, and false on its timeout", async () => {
  const gate = untilGate(() => true);
  assert.equal(await gate.done(1), false, "not armed yet");
  gate.arm();
  const waiting = gate.done(1000);
  gate.see(5);
  assert.equal(await waiting, true);
});
