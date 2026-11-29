import { test } from "node:test";
import assert from "node:assert/strict";

import {
  coveredFaults, stillFaults, pinnedFaults, floats, interactiveFaults, layoutFaults, parseColor, composite, contrastRatio,
  contrastFaults, hoverFaults, pillFaults, hoverStableFaults,
} from "./checks.mjs";
import { rowKindOf, rowKey } from "./frames.mjs";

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
  const live = box(9, 40, 60, { kind: "live-block", block: "tool", key: "Bash" });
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

test("covered: a control floats when it or an ancestor below its scroller is positioned out of the flow", () => {
  const at = (position, more = {}) => ({ position, scroller: false, dialog: false, ...more });
  assert.equal(floats([at("static"), at("static"), at("absolute")]), true, "a button in an absolute wrapper");
  assert.equal(floats([at("sticky")]), true);
  assert.equal(floats([at("static"), at("relative"), at("static")]), false);
  assert.equal(floats([]), false);
  assert.equal(floats([at("static"), at("absolute", { scroller: true })]), false, "the scroller's own positioning");
  assert.equal(floats([at("static"), at("relative", { scroller: true }), at("fixed")]), false, "beyond the scroller");
});

test("covered: a control inside a dialog is the dialog's, drawn over the page on purpose", () => {
  const at = (position, more = {}) => ({ position, scroller: false, dialog: false, ...more });
  assert.equal(floats([at("absolute"), at("fixed", { dialog: true })]), false);
  assert.equal(floats([at("static", { dialog: true })]), false);
});

test("still: rows below the change move with it, and that is no fault", () => {
  const log = { marks: ["r"], frames: [frame(0, [box(1, 0, 40), box(2, 50, 40)]), frame(16, [box(1, 0, 80), box(2, 90, 40)])] };
  assert.deepEqual(stillFaults(log), []);
});

test("still: a row above the change that moved only by scrolling stays put in the content", () => {
  const s0 = { top: 0, height: 2000, client: 500, y: 0 };
  const s1 = { top: 30, height: 2040, client: 500, y: 0 };
  const log = { marks: ["r"], frames: [frame(0, [box(1, 0, 10), box(2, 50, 40)], s0), frame(16, [box(1, -30, 10), box(2, 20, 80)], s1)] };
  assert.deepEqual(stillFaults(log), []);
});

test("still: a live block pairs only after its own turn's prompt", () => {
  const earlier = box(5, -100, 60, { kind: "assistant-text", key: "Echo: hello" });
  const prompt = box(1, 0, 30, { kind: "user-text", key: "hello" });
  const live = box(9, 40, 60, { kind: "live-block", key: "Echo: hel" });
  const settled = box(3, 40, 60, { kind: "assistant-text", key: "Echo: hello" });
  assert.deepEqual(stillFaults({ marks: ["r"], frames: [frame(0, [earlier, prompt, live]), frame(16, [earlier, prompt, settled])] }), []);
});

test("still: a live block naming its kind skips a row of another kind where it stood", () => {
  const live = box(9, 40, 60, { kind: "live-block", block: "tool", key: "Bash" });
  const text = box(3, 40, 60, { kind: "assistant-text", key: "Bash it" });
  const tool = box(4, 80, 60, { kind: "tool-name", key: "Bash" });
  const faults = stillFaults({ marks: ["r"], frames: [frame(0, [live]), frame(16, [text, tool])] });
  assert.equal(faults.length, 1);
  assert.match(faults[0], /settled as tool-name "Bash" 40px lower/);
});

test("still: a live block that goes without a settled row is a fault", () => {
  const live = box(9, 40, 60, { kind: "live-block", key: "Echo: hel" });
  const faults = stillFaults({ marks: ["r"], frames: [frame(0, [live]), frame(16, [])] });
  assert.equal(faults.length, 1);
  assert.match(faults[0], /live block "Echo: hel" went away with no row to settle into/);
});

test("still and pinned refuse a log they cannot judge", () => {
  assert.throws(() => stillFaults({ marks: [".none"], frames: [frame(0, []), frame(16, [])] }), /marked nothing/);
  assert.throws(() => stillFaults({ marks: ["r"], frames: [frame(0, [box(1, 0, 10)])] }), /fewer than two frames/);
  assert.throws(() => stillFaults({ marks: ["r"], dropped: 3, frames: [frame(0, [box(1, 0, 10)]), frame(16, [box(1, 0, 10)])] }), /dropped/);
  const away = { top: 300, height: 2000, client: 500, y: 0 };
  assert.throws(() => pinnedFaults({ marks: ["r"], frames: [frame(0, [], away), frame(16, [], away)] }), /no row/);
  assert.throws(() => pinnedFaults({ marks: ["r"], frames: [frame(0, [], away)] }), /fewer than two frames/);
});

test("pinned: the row at the top of the view going away is a fault", () => {
  const away = { top: 300, height: 2000, client: 500, y: 100 };
  const faults = pinnedFaults({ marks: ["r"], frames: [frame(0, [box(2, 90, 40), box(3, 140, 40)], away), frame(16, [box(3, 140, 40)], away)] });
  assert.equal(faults.length, 1);
  assert.match(faults[0], /"row 2" at the top of the view went away/);
});

test("pinned: the top row redrawn as a new element is followed by its text", () => {
  const away = { top: 300, height: 2000, client: 500, y: 100 };
  const log = { marks: ["r"], frames: [frame(0, [box(2, 90, 40)], away), frame(16, [box(7, 90, 40, { key: "row 2" })], away)] };
  assert.deepEqual(pinnedFaults(log), []);
});

test("a row's key leaves out text drawn from the wall clock", () => {
  const text = (data) => ({ nodeType: 3, data });
  const el = (attrs, ...childNodes) => ({ nodeType: 1, hasAttribute: (k) => k in attrs, childNodes });
  const row = el({}, text("Question 3 "), el({ "data-clock": "" }, text("5s ago")), el({}, text("  done")));
  assert.equal(rowKey(row), "Question 3 done");
});

/** A live block of `block` that settles at `settledY` as `kind`, beside an unrelated row of another kind at 40. */
const settles = (block, kind, liveKey, settledKey, settledY) => {
  const live = box(9, 40, 60, { kind: "live-block", block, key: liveKey });
  const decoy = box(5, 40, 60, { kind: kind === "assistant-text" ? "narration" : "assistant-text", key: settledKey });
  const row = box(3, settledY, 60, { kind, key: settledKey });
  return stillFaults({ marks: ["r"], frames: [frame(0, [live]), frame(16, [decoy, row])] });
};

test("still: a live text block settles as assistant-text", () => {
  assert.match(settles("text", "assistant-text", "Echo: hel", "Echo: hello", 52)[0], /settled as assistant-text "Echo: hello" 12px lower/);
  assert.deepEqual(settles("text", "assistant-text", "Echo: hel", "Echo: hello", 40), []);
});

test("still: a live thinking block settles as the transcript's thinking summary", () => {
  assert.match(settles("thinking", "thinking-summary", "Weighing", "Weighing it", 52)[0], /settled as thinking-summary/);
  assert.deepEqual(settles("thinking", "thinking-summary", "Weighing", "Weighing it", 40), []);
});

test("still: a live tool block settles as its tool-name, whose text its own begins with", () => {
  assert.match(settles("tool", "tool-name", "Bash: ls -la", "Bash:", 52)[0], /settled as tool-name "Bash:" 12px lower/);
  assert.deepEqual(settles("tool", "tool-name", "Bash: ls -la", "Bash:", 40), []);
});

test("still: a live block of a kind the check does not know pairs with a row of any kind", () => {
  assert.deepEqual(settles("chart", "tool-name", "Plot", "Plot it", 90), [], "the other kind's row where it stood");
});

const control = (extra = {}) => ({ name: "button[title=Go]", w: 24, h: 24, cursor: "pointer", editable: false, floats: false, hit: { inside: true }, ...extra });

test("interactive: a usable control passes, and so does content an overlay covers on purpose", () => {
  assert.deepEqual(interactiveFaults([control()]), []);
  // A row under an open menu or a dialog's backdrop: the floating layer is meant to take the click.
  assert.deepEqual(interactiveFaults([control({ hit: { other: "div[role=menu]", floats: true } })]), []);
  // An icon inside a clickable row: the click still reaches the row's handler.
  assert.deepEqual(interactiveFaults([control({ hit: { around: "button \"row\"", target: true } })]), []);
  // Scrolled out of view: nothing to hit-test.
  assert.deepEqual(interactiveFaults([control({ hit: null })]), []);
  // A text field shows the text cursor; a thumbnail says it zooms.
  assert.deepEqual(interactiveFaults([control({ cursor: "text", editable: true }), control({ cursor: "zoom-in" })]), []);
});

test("interactive: a hit box under 8px, the default cursor and a buried control are faults", () => {
  assert.match(interactiveFaults([control({ w: 6, h: 24 })])[0], /6x24px hit box/);
  assert.match(interactiveFaults([control({ w: 0, h: 0 })])[0], /0x0px hit box/);
  assert.match(interactiveFaults([control({ cursor: "default" })])[0], /cursor: default, not pointer/);
  // A dropdown's item drawn under the transcript: z-30 under a z-40 sibling.
  const buried = interactiveFaults([control({ name: "div[role=menuitem]", floats: true, hit: { other: "div \"transcript\"", floats: false } })]);
  assert.deepEqual(buried, ['div[role=menuitem] is under div "transcript": a click lands there']);
  // A floating menu under another floating layer is buried too.
  assert.equal(interactiveFaults([control({ floats: true, hit: { other: "div[role=dialog]", floats: true } })]).length, 1);
  // Page content covered by more page content (a negative margin, a stray box) is not an overlay.
  assert.equal(interactiveFaults([control({ hit: { other: "div", floats: false } })]).length, 1);
  // pointer-events: none on the control: its clicks reach a parent that does nothing with them.
  assert.match(interactiveFaults([control({ hit: { around: "div", target: false } })])[0], /lets its clicks through to div/);
});

const text = (extra = {}) => ({ name: "span", key: "Build check", w: 120, block: true, clientWidth: 120, fontSize: 14, chars: 11, ellipsis: false, cut: 0, ...extra });

test("layout: a page that fits, a code block scrolling sideways and an ellipsis with room pass", () => {
  assert.deepEqual(layoutFaults({ page: { scrollWidth: 800, clientWidth: 800 }, scrollers: [{ name: "pre", scrollWidth: 2000, clientWidth: 500, x: true }], texts: [text(), text({ ellipsis: true, w: 60 })] }), []);
  // An inline span has no clientWidth of its own.
  assert.deepEqual(layoutFaults({ texts: [text({ block: false, clientWidth: 0 })] }), []);
});

test("layout: sideways scroll, a title squeezed to nothing (56ef) or to one letter, and a hard clip are faults", () => {
  assert.match(layoutFaults({ page: { scrollWidth: 900, clientWidth: 800 } })[0], /page scrolls sideways: 900px of content in 800px/);
  assert.match(layoutFaults({ scrollers: [{ name: "div", scrollWidth: 640, clientWidth: 600, x: false }] })[0], /div scrolls sideways/);
  assert.match(layoutFaults({ texts: [text({ w: 0, clientWidth: 0, ellipsis: true })] })[0], /"Build check" is squeezed to 0px wide/);
  assert.match(layoutFaults({ texts: [text({ w: 40, clientWidth: 0 })] })[0], /squeezed/);
  assert.match(layoutFaults({ texts: [text({ w: 18, clientWidth: 18, ellipsis: true })] })[0], /cut to 18px, under two characters/);
  assert.match(layoutFaults({ texts: [text({ cut: 37 })] })[0], /clipped 37px with no ellipsis/);
  // Two characters of text cut short is not a squeeze; a 1px cut is within tolerance.
  assert.deepEqual(layoutFaults({ texts: [text({ w: 10, clientWidth: 10, ellipsis: true, chars: 2, key: "OK" }), text({ cut: 1 })] }), []);
  // A subtitle whose markup lets it give way (data-yields) may go, but not be hard-clipped.
  assert.deepEqual(layoutFaults({ texts: [text({ w: 0, clientWidth: 0, ellipsis: true, yields: true })] }), []);
  assert.match(layoutFaults({ texts: [text({ cut: 20, yields: true })] })[0], /clipped 20px/);
});

test("colours parse from every form WebKit computes, and composite", () => {
  assert.deepEqual(parseColor("rgb(13, 17, 23)"), [13, 17, 23, 1]);
  assert.deepEqual(parseColor("rgba(88, 166, 255, 0.16)"), [88, 166, 255, 0.16]);
  assert.deepEqual(parseColor("rgb(88 166 255 / 50%)"), [88, 166, 255, 0.5]);
  assert.deepEqual(parseColor("color(srgb 1 0.5 0 / 0.25)"), [255, 127.5, 0, 0.25]);
  assert.deepEqual(parseColor("#fff"), [255, 255, 255, 1]);
  assert.deepEqual(parseColor("transparent"), [0, 0, 0, 0]);
  assert.equal(parseColor("oklch(0.7 0.1 200)"), null);
  assert.deepEqual(composite([255, 255, 255, 0.5], [0, 0, 0, 1]), [127.5, 127.5, 127.5, 1]);
  assert.deepEqual(composite([0, 0, 0, 0], [10, 20, 30, 1]), [10, 20, 30, 1]);
});

test("contrast: WCAG ratios", () => {
  assert.equal(contrastRatio([0, 0, 0], [255, 255, 255]).toFixed(2), "21.00");
  assert.equal(contrastRatio([255, 255, 255], [255, 255, 255]).toFixed(2), "1.00");
  // GitHub Dark's text on its canvas, and its dim text.
  assert.ok(contrastRatio(parseColor("#c9d1d9"), parseColor("#0d1117")) > 11);
  assert.ok(contrastRatio(parseColor("#8b949e"), parseColor("#0d1117")) > 6);
});

const dark = parseColor("#0d1117");
const light = parseColor("#ffffff");

test("contrast: the themes' text and dim text pass", () => {
  assert.deepEqual(contrastFaults([
    { name: "p", key: "body", fg: parseColor("#c9d1d9"), bg: dark, body: true },
    { name: "span", key: "dim", fg: parseColor("#8b949e"), bg: dark, body: false },
    { name: "p", key: "body", fg: parseColor("#1f2328"), bg: light, body: true },
    { name: "span", key: "dim", fg: parseColor("#656d76"), bg: light, body: false },
  ]), []);
});

test("contrast: light text on a light fill, white on the dark theme's accent and faded body text are faults", () => {
  const quote = contrastFaults([{ name: "blockquote", key: "a quote", fg: parseColor("#eaeef2"), bg: light, body: false }]);
  assert.match(quote[0], /blockquote "a quote" has contrast 1\.1\d:1 \(under 3:1\)/);
  assert.match(contrastFaults([{ name: "button", key: "+ Claude", fg: [255, 255, 255, 1], bg: parseColor("#58a6ff"), body: false }])[0], /2\.5\d:1/);
  // Body text at 40% opacity: dim enough to pass 3:1, not the 4.5:1 body text needs.
  const faded = contrastFaults([{ name: "p", key: "faded", fg: [...parseColor("#c9d1d9").slice(0, 3), 0.4], bg: dark, body: true }]);
  assert.match(faded[0], /under 4\.5:1/);
});

test("hover-stable: rows that keep their height pass; one that grows on hover fails", () => {
  const rows = [{ name: "row A", h: 40 }, { name: "row B", h: 40 }];
  assert.deepEqual(hoverFaults(rows, [{ hovered: 0, heights: [40.5, 40] }, { hovered: 1, heights: [40, 41] }]), []);
  const grown = hoverFaults(rows, [{ hovered: 0, heights: [46, 40] }]);
  assert.deepEqual(grown, ["row A changes height by 6px on its own hover"]);
  assert.deepEqual(hoverFaults(rows, [{ hovered: 0, heights: [40, 37] }]), ["row B changes height by -3px on row A's hover"]);
});

test("hover-stable: neighbouring pills need a gap, along their own axis", () => {
  const item = (name, y, pill, extra = {}) => ({ name, group: 1, x: 0, y, w: 200, h: 28, pill, ...extra });
  assert.deepEqual(pillFaults([item("a", 0, true), item("b", 30, true)]), []);
  assert.deepEqual(pillFaults([item("a", 0, true), item("b", 28, false)]), []);
  assert.deepEqual(pillFaults([item("a", 0, true), item("b", 28, true, { group: 2 })]), []);
  assert.deepEqual(pillFaults([item("a", 0, true), item("b", 28, true)]), ["a and b are pills 0px apart: they touch"]);
  // Side by side: the horizontal gap counts.
  const chip = (name, x) => ({ name, group: 1, x, y: 0, w: 60, h: 20, pill: true });
  assert.deepEqual(pillFaults([chip("x", 0), chip("y", 64)]), []);
  assert.equal(pillFaults([chip("x", 0), chip("y", 60)]).length, 1);
});

test("hover-stable: a pill drawn by a hover that touches a selected one is named with the hover", () => {
  const item = (name, y, pill) => ({ name, group: 1, x: 0, y, w: 200, h: 28, pill });
  const before = { rows: [{ name: "Opus", h: 28 }, { name: "Sonnet", h: 28 }], items: [item("Opus", 0, true), item("Sonnet", 28, false)] };
  const faults = hoverStableFaults(before, [{ hovered: 1, heights: [28, 28], items: [item("Opus", 0, true), item("Sonnet", 28, true)] }]);
  assert.deepEqual(faults, ["Opus and Sonnet are pills 0px apart: they touch on Sonnet's hover"]);
});
