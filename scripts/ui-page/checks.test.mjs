import { test } from "node:test";
import assert from "node:assert/strict";

import { coveredFaults, stillFaults, pinnedFaults } from "./checks.mjs";
import { rowKindOf } from "./frames.mjs";

const rect = (x, y, w, h) => ({ x, y, w, h });
const box = (id, y, h, extra = {}) => ({ mark: 0, id, kind: "assistant-text", key: `row ${id}`, x: 0, y, w: 300, h, ...extra });
const frame = (t, boxes, scroll = { top: 0, height: 2000, client: 500, y: 0 }) => ({ t, dt: 16, scroll, boxes });

test("covered: a control drawn over visible text is a fault", () => {
  const texts = [{ key: "the newest prompt", rect: rect(10, 400, 200, 20), inside: [] }];
  const controls = [{ name: "button[title=Scroll to top]", rect: rect(150, 390, 40, 40) }];
  const faults = coveredFaults(texts, controls, () => 0);
  assert.equal(faults.length, 1);
  assert.match(faults[0], /button\[title=Scroll to top\] covers "the newest prompt" .*40x20/);
});

test("covered: no overlap, a control's own text and a control drawn under the text pass", () => {
  const controls = [{ name: "button", rect: rect(150, 390, 40, 40) }];
  assert.deepEqual(coveredFaults([{ key: "far", rect: rect(10, 10, 50, 20), inside: [] }], controls, () => 0), []);
  assert.deepEqual(coveredFaults([{ key: "Send", rect: rect(155, 400, 30, 20), inside: [0] }], controls, () => 0), []);
  assert.deepEqual(coveredFaults([{ key: "over it", rect: rect(150, 400, 30, 20), inside: [] }], controls, () => -1), []);
});

test("still: a row above the one that changes must not move", () => {
  const ok = { marks: ["r"], frames: [frame(0, [box(1, 0, 40), box(2, 50, 40)]), frame(16, [box(1, 0, 40), box(2, 50, 80)])] };
  assert.deepEqual(stillFaults(ok), []);
  const moved = { marks: ["r"], frames: [frame(0, [box(1, 0, 40), box(2, 50, 40)]), frame(16, [box(1, 6, 40), box(2, 56, 80)])] };
  const faults = stillFaults(moved);
  assert.equal(faults.length, 1);
  assert.match(faults[0], /"row 1" above a changing row moved 6px/);
});

test("still: a row moved by scrolling has not moved in the content", () => {
  const s0 = { top: 0, height: 2000, client: 500, y: 0 };
  const s1 = { top: 30, height: 2040, client: 500, y: 0 };
  const log = { marks: ["r"], frames: [frame(0, [box(1, 0, 40), box(2, 50, 40)], s0), frame(16, [box(1, -30, 40), box(2, 20, 80)], s1)] };
  assert.deepEqual(stillFaults(log), []);
});

test("still: a live block settles into its row in place", () => {
  const prompt = box(1, 0, 30, { kind: "user-text", key: "hello" });
  const live = box(9, 40, 60, { kind: "live-block", key: "Echo: hel" });
  const settled = (y, h) => box(3, y, h, { kind: "assistant-text", key: "Echo: hello" });
  const run = (y, h) => ({ marks: ["r"], frames: [frame(0, [prompt, live]), frame(16, [prompt, settled(y, h)])] });
  assert.deepEqual(stillFaults(run(40, 60)), []);
  const lower = stillFaults(run(52, 60));
  assert.equal(lower.length, 1);
  assert.match(lower[0], /live block "Echo: hel" settled as assistant-text "Echo: hello" 12px lower/);
  assert.match(stillFaults(run(40, 75))[0], /height 60px became 75px/);
});

test("still: a live block naming its kind pairs only with a row of that kind", () => {
  const live = box(9, 40, 60, { kind: "live-block", block: "tool-name", key: "Bash" });
  const text = box(3, 80, 60, { kind: "assistant-text", key: "Bash it" });
  const tool = box(4, 40, 60, { kind: "tool-name", key: "Bash" });
  assert.deepEqual(stillFaults({ marks: ["r"], frames: [frame(0, [live]), frame(16, [text, tool])] }), []);
});

test("pinned: a reader at the bottom stays at the bottom", () => {
  const bottom = { top: 1500, height: 2000, client: 500, y: 0 };
  const grown = { top: 1500, height: 2100, client: 500, y: 0 };
  const followed = { top: 1600, height: 2100, client: 500, y: 0 };
  assert.deepEqual(pinnedFaults({ marks: ["r"], frames: [frame(0, [], bottom), frame(16, [], followed)] }), []);
  const left = pinnedFaults({ marks: ["r"], frames: [frame(0, [], bottom), frame(16, [], grown)] });
  assert.equal(left.length, 1);
  assert.match(left[0], /reader at the bottom is 100px from it/);
});

test("pinned: a reader scrolled away keeps the row at the top of its view still", () => {
  const away = { top: 300, height: 2000, client: 500, y: 100 };
  const rows = (dy) => [box(1, 40 + dy, 40), box(2, 90 + dy, 40), box(3, 140 + dy, 40)];
  assert.deepEqual(pinnedFaults({ marks: ["r"], frames: [frame(0, rows(0), away), frame(16, rows(0), away)] }), []);
  const pushed = pinnedFaults({ marks: ["r"], frames: [frame(0, rows(0), away), frame(16, rows(24), away)] });
  assert.equal(pushed.length, 1);
  assert.match(pushed[0], /"row 2" at the top of the view moved 24px/);
});

test("row kinds follow the rows contract", () => {
  const el = (attrs) => ({ getAttribute: (k) => attrs[k] ?? null, hasAttribute: (k) => k in attrs, tagName: "DIV" });
  assert.equal(rowKindOf(el({ "data-seg-id": "3:1:tool-name" })), "tool-name");
  assert.equal(rowKindOf(el({ "data-chat-block": "" })), "live-block");
  assert.equal(rowKindOf(el({ "data-chat-prompt": "" })), "live-prompt");
  assert.equal(rowKindOf(el({})), "div");
});
