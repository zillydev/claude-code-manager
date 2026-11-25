// Page side of `scripts/ui frames`: a box log of marked elements on every animation frame.
// scripts/ui injects this file with its import and export lines removed; node --test imports it.

/** A row's kind, as the rows contract names it. */
function rowKindOf(el) {
  const seg = el.getAttribute("data-seg-id");
  if (seg) return seg.slice(seg.lastIndexOf(":") + 1);
  if (el.hasAttribute("data-chat-block")) return "live-block";
  if (el.hasAttribute("data-chat-prompt")) return "live-prompt";
  return el.tagName.toLowerCase();
}

/** The first 80 characters of an element's text, leaving out what is drawn from the wall clock. */
function rowKey(el) {
  let text = "";
  const walk = (node) => {
    for (const child of node.childNodes) {
      if (text.length > 400) return;
      if (child.nodeType === 3) text += child.data;
      else if (child.nodeType === 1 && !child.hasAttribute("data-clock")) walk(child);
    }
  };
  walk(el);
  return text.replace(/\s+/g, " ").trim().slice(0, 80);
}

function scrollable(el) {
  const s = getComputedStyle(el);
  return /(auto|scroll|overlay)/.test(s.overflowY) && el.scrollHeight > el.clientHeight;
}

/** `sel`'s element; else the scroll container of the first mark; else the largest scrolling element; else the page. */
function findScroller(sel, marks) {
  if (sel) {
    const el = document.querySelector(sel);
    if (!el) throw new Error(`no scroller matches ${sel}`);
    return el;
  }
  for (const mark of marks) {
    for (let el = document.querySelector(mark)?.parentElement; el; el = el.parentElement) {
      if (scrollable(el)) return el;
    }
  }
  let best = null;
  let area = 0;
  for (const el of document.querySelectorAll("body *")) {
    if (!scrollable(el)) continue;
    const r = el.getBoundingClientRect();
    if (r.width * r.height > area) [best, area] = [el, r.width * r.height];
  }
  return best || document.scrollingElement;
}

const round = (v) => Math.round(v * 10) / 10;

/**
 * `--until` judged frame by frame: only frames seen after `arm()` (once `--during` has run) count, and an expression
 * that throws ends every wait with its error.
 */
function untilGate(holds) {
  const gate = { met: null, error: null, armed: false, waiters: [] };
  const settle = (fn) => {
    for (const w of gate.waiters.splice(0)) {
      clearTimeout(w.timer);
      fn(w);
    }
  };
  gate.arm = () => {
    gate.armed = true;
  };
  gate.see = (t) => {
    if (!gate.armed || gate.met !== null || gate.error) return;
    try {
      if (holds()) {
        gate.met = t;
        settle((w) => w.resolve(true));
      }
    } catch (e) {
      gate.error = e instanceof Error ? e : new Error(String(e));
      settle((w) => w.reject(gate.error));
    }
  };
  gate.done = (ms) => {
    if (gate.error) return Promise.reject(gate.error);
    if (gate.met !== null || !gate.armed) return Promise.resolve(gate.met !== null);
    return new Promise((resolve, reject) => {
      gate.waiters.push({ resolve, reject, timer: setTimeout(() => resolve(false), ms) });
    });
  };
  return gate;
}

/** Starts the log, with `--until` (a page expression) judged by `untilGate`. */
function framesStart({ marks = [], scroller = null, until = null, max = 3000 } = {}) {
  window.__cmFrames?.stop();
  const sc = findScroller(scroller, marks);
  const ids = new WeakMap();
  let nextId = 0;
  const idOf = (el) => {
    if (!ids.has(el)) ids.set(el, nextId++);
    return ids.get(el);
  };
  const gate = untilGate(until ? new Function(`return !!(${until});`) : () => true);
  const rec = { marks, frames: [], running: true, t0: null, last: null, dropped: 0, gate };
  const tick = (now) => {
    if (!rec.running) return;
    requestAnimationFrame(tick);
    if (rec.t0 === null) rec.t0 = now;
    const top = sc === document.scrollingElement ? 0 : sc.getBoundingClientRect().top;
    const frame = {
      t: Math.round(now - rec.t0),
      dt: rec.last === null ? 0 : Math.round(now - rec.last),
      scroll: { top: round(sc.scrollTop), height: sc.scrollHeight, client: sc.clientHeight, y: round(top) },
      boxes: [],
    };
    marks.forEach((sel, mark) => {
      for (const el of document.querySelectorAll(sel)) {
        const r = el.getBoundingClientRect();
        if (r.width === 0 && r.height === 0) continue;
        const b = { mark, id: idOf(el), kind: rowKindOf(el), key: rowKey(el), x: round(r.left), y: round(r.top), w: round(r.width), h: round(r.height) };
        const block = el.getAttribute("data-chat-block");
        if (block) b.block = block;
        frame.boxes.push(b);
      }
    });
    rec.frames.push(frame);
    gate.see(frame.t);
    if (rec.frames.length > max) {
      rec.frames.shift();
      rec.dropped++;
    }
    rec.last = now;
  };
  rec.stop = () => {
    rec.running = false;
    return { marks: rec.marks, dropped: rec.dropped, until: gate.met, frames: rec.frames };
  };
  window.__cmFrames = rec;
  requestAnimationFrame(tick);
  // Resolves on the first recorded frame, so whatever the caller does next is in the log.
  return new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(true))));
}

function framesStop() {
  const rec = window.__cmFrames;
  if (!rec) throw new Error("no frames recording is running");
  window.__cmFrames = null;
  return rec.stop();
}

export { rowKindOf, rowKey, untilGate, findScroller, framesStart, framesStop };
