// Page side of `scripts/ui check`: the checks' judgements are pure functions over boxes and the frames log,
// so node --test runs them; the collectors read the page. scripts/ui injects this after frames.mjs.
import { rowKey } from "./frames.mjs";

const TOLERANCE = 1;
const quote = (key) => JSON.stringify(key.length > 40 ? key.slice(0, 40) + "…" : key);

function overlap(a, b) {
  const x = Math.max(a.x, b.x);
  const y = Math.max(a.y, b.y);
  const w = Math.min(a.x + a.w, b.x + b.w) - x;
  const h = Math.min(a.y + a.h, b.y + b.h) - y;
  return w >= 1 && h >= 1 ? { x, y, w, h } : null;
}

/**
 * Text drawn under a control. `texts`: {key, rect, inside: [control index]}; `controls`: {name, rect};
 * `topControlAt(x, y)`: the index of the control drawn topmost there, or -1.
 */
function coveredFaults(texts, controls, topControlAt) {
  const faults = [];
  controls.forEach((control, ci) => {
    for (const text of texts) {
      if (text.inside.includes(ci)) continue;
      const o = overlap(text.rect, control.rect);
      if (!o || topControlAt(o.x + o.w / 2, o.y + o.h / 2) !== ci) continue;
      faults.push(`${control.name} covers ${quote(text.key)} at ${Math.round(o.x)},${Math.round(o.y)} ${Math.round(o.w)}x${Math.round(o.h)}px`);
    }
  });
  return faults;
}

/** Whether a control floats: it or an ancestor below its scroller (`chain`: {position, scroller, dialog}, its own
 * first) is fixed, absolute or sticky. One inside a dialog belongs to it: a dialog covers the page on purpose. */
function floats(chain) {
  if (chain.some((c) => c.dialog)) return false;
  for (const c of chain) {
    if (c.scroller) return false;
    if (c.position === "fixed" || c.position === "absolute" || c.position === "sticky") return true;
  }
  return false;
}

/** Throws (scripts/ui exits 2) on a log no judgement can be made from. */
function judgeable(log, needRows) {
  if (log.dropped) throw new Error(`the frames log dropped ${log.dropped} frames: shorten the run`);
  if (log.frames.length < 2) throw new Error("the run recorded fewer than two frames");
  if (needRows && !log.frames.some((f) => f.boxes.length)) throw new Error(`${log.marks.join(", ")} marked nothing`);
}

/** The row kinds a live block of each `data-chat-block` kind settles as; a kind not named here pairs with any. */
const SETTLES_AS = { text: ["assistant-text"], thinking: ["thinking-summary"], tool: ["tool-name"] };
const settlesAs = (live, row) => !SETTLES_AS[live.block] || SETTLES_AS[live.block].includes(row.kind);
// A settled row's text begins with the live block's (text still streaming), or the live block's with the row's (a
// tool's live line carries its input after the name).
const sameText = (live, row) => live.key && row.key && (row.key.startsWith(live.key) || live.key.startsWith(row.key));

/** A box's top in its scroller's content, so scrolling does not read as moving. */
const contentY = (box, frame) => box.y - frame.scroll.y + frame.scroll.top;

/** Rows above the one that changes keep their place, and a live block settles where it stood: it pairs with the
 * first settled row after its turn's prompt that it settles as (`SETTLES_AS`) and whose text matches its own. */
function stillFaults(log, tol = TOLERANCE) {
  judgeable(log, true);
  const faults = [];
  const moved = new Set();
  const frames = log.frames;
  for (let i = 1; i < frames.length; i++) {
    const [f0, f1] = [frames[i - 1], frames[i]];
    const before = new Map(f0.boxes.map((b) => [b.id, b]));
    const after = new Map(f1.boxes.map((b) => [b.id, b]));
    const changed = new Set();
    let changeTop = Infinity;
    const change = (id, b, f) => {
      changed.add(id);
      changeTop = Math.min(changeTop, contentY(b, f));
    };
    for (const [id, b0] of before) {
      const b1 = after.get(id);
      if (!b1) change(id, b0, f0);
      else if (Math.abs(b1.h - b0.h) > tol || b1.key !== b0.key) change(id, b1, f1);
    }
    for (const [id, b1] of after) if (!before.has(id)) change(id, b1, f1);
    if (!changed.size) continue;
    for (const [id, b1] of after) {
      const b0 = before.get(id);
      if (!b0 || changed.has(id) || moved.has(id)) continue;
      const y0 = contentY(b0, f0);
      if (y0 + b0.h > changeTop + tol) continue;
      const dy = contentY(b1, f1) - y0;
      if (Math.abs(dy) > tol) {
        moved.add(id);
        faults.push(`${b1.kind} ${quote(b1.key)} above a changing row moved ${Math.round(dy)}px at ${f1.t}ms`);
      }
    }
  }
  const lastSeen = new Map();
  frames.forEach((f, i) => f.boxes.forEach((b) => b.kind === "live-block" && lastSeen.set(b.id, i)));
  for (const [id, i] of lastSeen) {
    if (i === frames.length - 1) continue;
    const f0 = frames[i];
    const live = f0.boxes.find((b) => b.id === id);
    const y0 = contentY(live, f0);
    const prompts = f0.boxes.filter((b) => (b.kind === "user-text" || b.kind === "live-prompt") && contentY(b, f0) <= y0);
    const after = prompts.length ? Math.max(...prompts.map((b) => contentY(b, f0))) : -Infinity;
    let paired = false;
    for (const f1 of frames.slice(i + 1)) {
      const row = f1.boxes
        .filter((b) => !b.kind.startsWith("live-") && b.kind !== "user-text" && contentY(b, f1) >= after - tol)
        .filter((b) => settlesAs(live, b) && sameText(live, b))
        .sort((a, b) => contentY(a, f1) - contentY(b, f1))[0];
      if (!row) continue;
      const dy = contentY(row, f1) - y0;
      const what = `live block ${quote(live.key)} settled as ${row.kind} ${quote(row.key)}`;
      if (Math.abs(dy) > tol) faults.push(`${what} ${Math.round(Math.abs(dy))}px ${dy > 0 ? "lower" : "higher"} at ${f1.t}ms`);
      if (Math.abs(row.h - live.h) > tol) faults.push(`${what}: its height ${Math.round(live.h)}px became ${Math.round(row.h)}px at ${f1.t}ms`);
      paired = true;
      break;
    }
    if (!paired) faults.push(`live block ${quote(live.key)} went away with no row to settle into at ${frames[i + 1].t}ms`);
  }
  return faults;
}

/** A reader at the bottom is still there at the end; a reader scrolled away sees the row at the top of its view stay put. */
function pinnedFaults(log, tol = TOLERANCE) {
  judgeable(log, false);
  const frames = log.frames;
  const first = frames[0];
  const gap = (f) => f.scroll.height - f.scroll.client - f.scroll.top;
  if (gap(first) <= tol) {
    const last = frames[frames.length - 1];
    return gap(last) > tol ? [`the reader at the bottom is ${Math.round(gap(last))}px from it at ${last.t}ms`] : [];
  }
  const top = first.boxes.filter((b) => b.y + b.h > first.scroll.y + tol).sort((a, b) => a.y - b.y)[0];
  if (!top) throw new Error(`the reader is scrolled away and ${log.marks.join(", ")} found no row in view to follow`);
  for (const f of frames.slice(1)) {
    const b = f.boxes.find((x) => x.id === top.id) ?? f.boxes.find((x) => x.key === top.key && x.kind === top.kind);
    if (!b) return [`${top.kind} ${quote(top.key)} at the top of the view went away at ${f.t}ms`];
    if (Math.abs(b.y - top.y) > tol) return [`${top.kind} ${quote(top.key)} at the top of the view moved ${Math.round(b.y - top.y)}px at ${f.t}ms`];
  }
  return [];
}

function describe(el) {
  const attr = ["title", "aria-label"].map((a) => el.getAttribute(a) && `[${a}=${JSON.stringify(el.getAttribute(a))}]`).find(Boolean);
  return el.tagName.toLowerCase() + (attr || (el.innerText ? ` ${JSON.stringify(el.innerText.trim().slice(0, 30))}` : ""));
}

/** The page's visible text, clipped to each scroller's visible box, and the controls drawn over the page. */
function coveredInPage(controlsSel) {
  const shown = (el) => el.checkVisibility({ opacityProperty: true, visibilityProperty: true });
  const chain = (el) => {
    const out = [];
    for (let at = el; at && at !== document.body; at = at.parentElement) {
      const s = getComputedStyle(at);
      const dialog = at.getAttribute("role") === "dialog" || at.getAttribute("aria-modal") === "true";
      out.push({ position: s.position, scroller: at !== el && /(auto|scroll)/.test(s.overflowY), dialog });
    }
    return out;
  };
  const controls = [...document.querySelectorAll("button, a[href], [role=button]")]
    .filter((el) => shown(el) && floats(chain(el)))
    .concat(controlsSel ? [...document.querySelectorAll(controlsSel)].filter(shown) : []);
  const unique = [...new Set(controls)];
  const boxOf = (r) => ({ x: r.left, y: r.top, w: r.width, h: r.height });
  const clip = (el) => {
    let r = { x: 0, y: 0, w: innerWidth, h: innerHeight };
    for (let p = el.parentElement; p && r; p = p.parentElement) {
      if (/(auto|scroll|hidden|clip)/.test(getComputedStyle(p).overflow)) r = overlap(r, boxOf(p.getBoundingClientRect()));
    }
    return r;
  };
  const texts = [];
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const node = walk.currentNode;
    const el = node.parentElement;
    if (!node.data.trim() || !el || !shown(el)) continue;
    const range = document.createRange();
    range.selectNodeContents(node);
    const box = clip(el);
    if (!box) continue;
    const inside = unique.map((c, i) => (c.contains(el) ? i : -1)).filter((i) => i >= 0);
    for (const r of range.getClientRects()) {
      const visible = overlap(boxOf(r), box);
      if (visible) texts.push({ key: rowKey(el) || node.data.trim().slice(0, 80), rect: visible, inside });
    }
  }
  const topControlAt = (x, y) => {
    const hit = document.elementFromPoint(x, y);
    return hit ? unique.findIndex((c) => c.contains(hit)) : -1;
  };
  return coveredFaults(texts, unique.map((el) => ({ name: describe(el), rect: boxOf(el.getBoundingClientRect()) })), topControlAt);
}

export { coveredFaults, stillFaults, pinnedFaults, floats, coveredInPage };
