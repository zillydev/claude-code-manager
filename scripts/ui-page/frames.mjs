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

/** Starts the log. `until`, a page expression, is judged on every frame; `done(ms)` resolves once it held. */
function framesStart({ marks = [], scroller = null, until = null, max = 3000 } = {}) {
  window.__cmFrames?.stop();
  const sc = findScroller(scroller, marks);
  const ids = new WeakMap();
  let nextId = 0;
  const idOf = (el) => {
    if (!ids.has(el)) ids.set(el, nextId++);
    return ids.get(el);
  };
  const holds = until ? new Function(`return !!(${until});`) : null;
  const rec = { marks, frames: [], running: true, t0: null, last: null, dropped: 0, met: null, waiters: [] };
  rec.done = (ms) =>
    rec.met !== null || !holds
      ? Promise.resolve(rec.met !== null)
      : new Promise((resolve) => {
          const waiter = { resolve, timer: setTimeout(() => resolve(false), ms) };
          rec.waiters.push(waiter);
        });
  const tick = (now) => {
    if (!rec.running) return;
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
    if (holds && rec.met === null && holds()) {
      rec.met = frame.t;
      for (const w of rec.waiters.splice(0)) {
        clearTimeout(w.timer);
        w.resolve(true);
      }
    }
    if (rec.frames.length > max) {
      rec.frames.shift();
      rec.dropped++;
    }
    rec.last = now;
    requestAnimationFrame(tick);
  };
  rec.stop = () => {
    rec.running = false;
    return { marks: rec.marks, dropped: rec.dropped, until: rec.met, frames: rec.frames };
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

export { rowKindOf, rowKey, findScroller, framesStart, framesStop };
