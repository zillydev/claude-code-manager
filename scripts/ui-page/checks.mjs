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

// --- interactive, layout, contrast, hover-stable: pure judgements first, then their collectors ---

/** Smallest hit box, in CSS px, a pointer can be expected to find. */
const MIN_HIT = 8;
// The cursors that say a click does something: zoom-in and zoom-out are a thumbnail's and its lightbox's.
const CLICK_CURSORS = ["pointer", "zoom-in", "zoom-out"];

/**
 * Controls a person cannot use. Each control: {name, w, h, cursor, editable, floats, hit}, where `hit` is what
 * `elementFromPoint` found at its visible centre: null when no part of it is in view, else {inside} (the control or a
 * descendant), {around, target} (an ancestor; `target`: that ancestor takes the click itself) or {other, floats}
 * (anything else, and whether that floats). Content under a floating layer (a menu, a popover, a dialog's backdrop)
 * is covered on purpose; a floating control under anything, or a fixed control under the page, is buried.
 */
function interactiveFaults(controls, min = MIN_HIT) {
  const faults = [];
  for (const c of controls) {
    if (c.w < min || c.h < min) faults.push(`${c.name} has a ${Math.round(c.w)}x${Math.round(c.h)}px hit box (under ${min}px)`);
    if (!c.editable && !CLICK_CURSORS.includes(c.cursor)) faults.push(`${c.name} shows cursor: ${c.cursor}, not pointer`);
    const hit = c.hit;
    if (!hit || hit.inside || (hit.around && hit.target)) continue;
    if (hit.around) faults.push(`${c.name} lets its clicks through to ${hit.around}`);
    else if (c.floats || !hit.floats) faults.push(`${c.name} is under ${hit.other}: a click lands there`);
  }
  return faults;
}

/**
 * What breaks a layout. `page`: {scrollWidth, clientWidth}; `scrollers`: {name, scrollWidth, clientWidth, x} where `x`
 * is whether it is meant to scroll sideways; `texts`: {name, key, w, block, clientWidth, fontSize, chars, ellipsis,
 * cut, yields} for an element with text of its own, `cut` the px its text runs past the box clipping it (0 when it
 * fits, or an ellipsis, a line clamp or a mask ends it) and `yields` that its markup lets it shrink away
 * (`data-yields`: a subtitle giving its room to the title).
 */
function layoutFaults({ page, scrollers = [], texts = [] }, tol = TOLERANCE) {
  const faults = [];
  if (page && page.scrollWidth > page.clientWidth + tol) {
    faults.push(`the page scrolls sideways: ${page.scrollWidth}px of content in ${page.clientWidth}px`);
  }
  for (const s of scrollers) {
    if (!s.x && s.scrollWidth > s.clientWidth + tol) {
      faults.push(`${s.name} scrolls sideways: ${s.scrollWidth}px of content in ${s.clientWidth}px`);
    }
  }
  for (const t of texts) {
    const what = `${t.name} ${quote(t.key)}`;
    if (t.yields) {
      if (t.cut > tol) faults.push(`${what} is clipped ${Math.round(t.cut)}px with no ellipsis`);
    } else if (t.w < 1 || (t.block && t.clientWidth === 0)) faults.push(`${what} is squeezed to ${Math.round(t.w)}px wide`);
    else if (t.ellipsis && t.chars > 2 && t.w < 2 * t.fontSize) {
      faults.push(`${what} is cut to ${Math.round(t.w)}px, under two characters`);
    } else if (t.cut > tol) faults.push(`${what} is clipped ${Math.round(t.cut)}px with no ellipsis`);
  }
  return faults;
}

/** [r, g, b, a] (0-255, a 0-1) from rgb(), rgba(), color(srgb …) or #hex; null for anything else. */
function parseColor(text) {
  const s = String(text).trim().toLowerCase();
  if (s === "transparent") return [0, 0, 0, 0];
  let m = s.match(/^#([0-9a-f]{3,8})$/);
  if (m) {
    const h = m[1].length <= 4 ? [...m[1]].map((c) => c + c).join("") : m[1];
    if (h.length !== 6 && h.length !== 8) return null;
    const n = (i) => parseInt(h.slice(i, i + 2), 16);
    return [n(0), n(2), n(4), h.length === 8 ? n(6) / 255 : 1];
  }
  m = s.match(/^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)(?:\s*[,/]\s*([\d.]+)(%?))?\s*\)$/);
  if (m) return [+m[1], +m[2], +m[3], m[4] === undefined ? 1 : m[5] ? m[4] / 100 : +m[4]];
  m = s.match(/^color\(srgb\s+([\d.e-]+)\s+([\d.e-]+)\s+([\d.e-]+)(?:\s*\/\s*([\d.]+)(%?))?\s*\)$/);
  if (m) return [m[1] * 255, m[2] * 255, m[3] * 255, m[4] === undefined ? 1 : m[5] ? m[4] / 100 : +m[4]];
  return null;
}

/** `top` drawn over `bottom` (each [r, g, b, a]). */
function composite(top, bottom) {
  const a = top[3] + bottom[3] * (1 - top[3]);
  if (a === 0) return [0, 0, 0, 0];
  const mix = (i) => (top[i] * top[3] + bottom[i] * bottom[3] * (1 - top[3])) / a;
  return [mix(0), mix(1), mix(2), a];
}

/** WCAG 2 contrast ratio of two opaque colours. */
function contrastRatio(fg, bg) {
  const lum = ([r, g, b]) => {
    const ch = (v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
    return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b);
  };
  const [hi, lo] = [lum(fg), lum(bg)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** Below this nothing reads; body text in the theme's own text colour must reach WCAG AA. */
const CONTRAST = { floor: 3, body: 4.5 };

/**
 * Text too faint to read. Each: {name, key, fg, bg} ([r, g, b, a]; `bg` opaque: the backgrounds under it composited)
 * and `body`: it is set in the theme's main text colour at body size, where 4.5 holds; every other text (dim,
 * accents, large) must reach 3.
 */
function contrastFaults(texts, limits = CONTRAST) {
  const faults = [];
  for (const t of texts) {
    const ratio = contrastRatio(composite(t.fg, t.bg), t.bg);
    const min = t.body ? limits.body : limits.floor;
    if (ratio < min) faults.push(`${t.name} ${quote(t.key)} has contrast ${ratio.toFixed(2)}:1 (under ${min}:1)`);
  }
  return faults;
}

/**
 * Rows that move under the pointer. `rows`: {name, h} before any hover; `samples`: {hovered, heights} with every row's
 * height while row `hovered` is; a row may change by `tol` px.
 */
function hoverFaults(rows, samples, tol = TOLERANCE) {
  const faults = [];
  for (const { hovered, heights } of samples) {
    heights.forEach((h, i) => {
      const dh = h - rows[i].h;
      if (Math.abs(dh) <= tol) return;
      const whose = i === hovered ? "its own" : `${rows[hovered].name}'s`;
      faults.push(`${rows[i].name} changes height by ${Math.round(dh)}px on ${whose} hover`);
    });
  }
  return faults;
}

/**
 * Pills that touch. `items`: {name, group, x, y, w, h, pill} in list order; two neighbours in one group both drawn as
 * pills (a fill of their own and rounded) need a gap between them, along the axis they are laid out on.
 */
function pillFaults(items) {
  const faults = [];
  for (let i = 1; i < items.length; i++) {
    const [a, b] = [items[i - 1], items[i]];
    if (a.group !== b.group || !a.pill || !b.pill) continue;
    const stacked = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x) > 0;
    const gap = stacked ? Math.max(b.y - (a.y + a.h), a.y - (b.y + b.h)) : Math.max(b.x - (a.x + a.w), a.x - (b.x + b.w));
    if (gap < 1) faults.push(`${a.name} and ${b.name} are pills ${Math.round(gap)}px apart: they touch`);
  }
  return faults;
}

// --- collectors: read the page into the shapes above ---

const shownEl = (el) => el.checkVisibility({ opacityProperty: true, visibilityProperty: true });

/** A React element's own click handler, read from the props React keeps on its node. */
function clicks(el) {
  const key = Object.keys(el).find((k) => k.startsWith("__reactProps$"));
  return !!(key && el[key]?.onClick);
}

const CONTROLS = "button, a[href], [role=button], [role=menuitem], [role=option], [role=tab], [role=menuitemradio], [role=menuitemcheckbox]";

/** The part of a box inside every clipping ancestor and the window, or null. */
function visibleBox(el) {
  const boxOf = (r) => ({ x: r.left, y: r.top, w: r.width, h: r.height });
  let r = overlap(boxOf(el.getBoundingClientRect()), { x: 0, y: 0, w: innerWidth, h: innerHeight });
  for (let p = el.parentElement; p && r; p = p.parentElement) {
    if (/(auto|scroll|hidden|clip)/.test(getComputedStyle(p).overflow)) r = overlap(r, boxOf(p.getBoundingClientRect()));
  }
  return r;
}

/** Resolves once every finite animation and transition running now has ended (a fade read half-way is not the
 * colour anyone looks at), or after `ms`; an endless one (a pulsing dot) is not waited on. */
function settled(ms = 1500) {
  const finite = document.getAnimations().filter((a) => a.playState === "running" && a.effect?.getComputedTiming().endTime !== Infinity);
  return Promise.race([Promise.allSettled(finite.map((a) => a.finished)), new Promise((done) => setTimeout(done, ms))]);
}

/** Whether an element is in a floating layer: a dialog, or fixed, absolute or sticky below its scroller. */
function floatsEl(el) {
  for (let at = el; at && at !== document.body; at = at.parentElement) {
    if (at.getAttribute("role") === "dialog" || at.getAttribute("aria-modal") === "true") return true;
    const s = getComputedStyle(at);
    if (at !== el && /(auto|scroll)/.test(s.overflowY)) return false;
    if (s.position === "fixed" || s.position === "absolute" || s.position === "sticky") return true;
  }
  return false;
}

async function interactiveInPage() {
  await settled();
  const inert = (el) => el.closest("[inert], [aria-hidden=true]") || el.matches(":disabled, [aria-disabled=true]") ||
    el.closest("fieldset:disabled");
  const semantic = [...document.querySelectorAll(CONTROLS)];
  // A row that takes clicks without a role: a React onClick on an element holding no control of its own, smaller than
  // half the window (a backdrop or a panel stopping propagation is not a row).
  const rows = [...document.querySelectorAll("div, li, span, tr, label, img, svg")].filter((el) => {
    if (!clicks(el) || el.matches(CONTROLS) || el.querySelector(CONTROLS) || el.closest(CONTROLS)) return false;
    const r = el.getBoundingClientRect();
    return r.width * r.height < (innerWidth * innerHeight) / 2;
  });
  const controls = [];
  for (const el of [...semantic, ...rows]) {
    if (!shownEl(el) || inert(el)) continue;
    const r = el.getBoundingClientRect();
    const box = visibleBox(el);
    if (!box) continue;
    const s = getComputedStyle(el);
    const c = { name: describe(el), w: r.width, h: r.height, cursor: s.cursor, editable: el.matches("input, textarea, select, [contenteditable=true]"), floats: floatsEl(el), hit: null };
    if (box.w >= 4 && box.h >= 4 && s.pointerEvents !== "none") {
      const hit = document.elementFromPoint(box.x + box.w / 2, box.y + box.h / 2);
      if (!hit || el.contains(hit)) c.hit = { inside: true };
      else if (hit.contains(el)) c.hit = { around: describe(hit), target: clicks(hit) || hit.matches(CONTROLS) };
      else c.hit = { other: describe(hit), floats: floatsEl(hit) };
    } else if (s.pointerEvents === "none") {
      c.hit = { around: "what is under it (pointer-events: none)", target: false };
    }
    controls.push(c);
  }
  return interactiveFaults(controls);
}

/** Elements with text of their own (a non-blank text node child), shown. */
function ownTextEls() {
  const out = new Set();
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const el = walk.currentNode.parentElement;
    if (walk.currentNode.data.trim() && el && !el.closest("script, style, noscript, template") && shownEl(el)) out.add(el);
  }
  return [...out];
}

// Meant to scroll sideways: code, tables, the terminal, or a scroller whose classes ask for it.
const SCROLLS_X = "pre, code, table, .xterm, .xterm *, [data-scroll-x]";
const declaresX = (el) => /(^|\s)overflow-(x-)?(auto|scroll)(\s|$)/.test(typeof el.className === "string" ? el.className : "");

async function layoutInPage() {
  await settled();
  const root = document.scrollingElement || document.documentElement;
  const page = { scrollWidth: root.scrollWidth, clientWidth: root.clientWidth };
  const scrollers = [];
  for (const el of document.querySelectorAll("body *")) {
    const s = getComputedStyle(el);
    if (!/(auto|scroll)/.test(s.overflowY) || !shownEl(el) || !visibleBox(el)) continue;
    scrollers.push({ name: describe(el), scrollWidth: el.scrollWidth, clientWidth: el.clientWidth,
      x: el.matches(SCROLLS_X) || declaresX(el) || s.overflowX === "scroll" });
  }
  const texts = [];
  for (const el of ownTextEls()) {
    const r = el.getBoundingClientRect();
    // A box squeezed to no width has no part in view: where it would be drawn is its parent's.
    const inView = visibleBox(el) || (r.height >= 1 && el.parentElement && visibleBox(el.parentElement));
    if (el.closest(SCROLLS_X) || !inView) continue;
    const s = getComputedStyle(el);
    const key = (el.innerText || el.textContent || "").trim();
    if (!key) continue;
    const t = { name: el.tagName.toLowerCase(), key, w: r.width, block: s.display !== "inline" && s.display !== "contents",
      clientWidth: el.clientWidth, fontSize: parseFloat(s.fontSize), chars: key.length, ellipsis: false, cut: 0,
      yields: !!el.closest("[data-yields]") };
    // Each box that clips it, out to the first scroller (scrolled text is not cut). A box ending its text with an
    // ellipsis draws it inside itself (range boxes still span the elided text); a line clamp or a mask ends the walk.
    const range = document.createRange();
    range.selectNodeContents(el);
    let lines = [...range.getClientRects()].filter((l) => l.width >= 1).map((l) => ({ left: l.left, right: l.right }));
    for (let at = el; at && at !== document.body && lines.length; at = at.parentElement) {
      const as = getComputedStyle(at);
      if (/(auto|scroll)/.test(as.overflowX)) break;
      if ((as.webkitLineClamp && as.webkitLineClamp !== "none") || (as.maskImage && as.maskImage !== "none")) break;
      if (!/(hidden|clip)/.test(as.overflowX)) continue;
      const clip = at.getBoundingClientRect();
      lines = lines.filter((l) => l.left < clip.right - 1 && l.right > clip.left + 1);
      if (as.textOverflow === "ellipsis" && at.scrollWidth > at.clientWidth) {
        t.ellipsis = true;
        lines = lines.map((l) => ({ left: Math.max(l.left, clip.left), right: Math.min(l.right, clip.right) }));
        continue;
      }
      for (const l of lines) t.cut = Math.max(t.cut, l.right - clip.right, clip.left - l.left);
    }
    texts.push(t);
  }
  return layoutFaults({ page, scrollers, texts });
}

/** Any CSS colour as [r, g, b, a], through a canvas where the computed value is not a form parseColor reads. */
function resolveColor(text) {
  const parsed = parseColor(text);
  if (parsed) return parsed;
  const c = (resolveColor.canvas ??= document.createElement("canvas").getContext("2d", { willReadFrequently: true }));
  c.clearRect(0, 0, 1, 1);
  c.fillStyle = "#000";
  c.fillStyle = text;
  c.fillRect(0, 0, 1, 1);
  const [r, g, b, a] = c.getImageData(0, 0, 1, 1).data;
  return [r, g, b, a / 255];
}

async function contrastInPage() {
  await settled();
  const rootBg = resolveColor(getComputedStyle(document.documentElement).backgroundColor);
  const canvas = composite(rootBg[3] ? rootBg : [0, 0, 0, 0], resolveColor(getComputedStyle(document.body).backgroundColor));
  const base = canvas[3] >= 1 ? canvas : composite(canvas, [255, 255, 255, 1]);
  const themeText = resolveColor(getComputedStyle(document.documentElement).getPropertyValue("--color-text").trim() || "#000");
  const texts = [];
  const seen = new Set();
  for (const el of ownTextEls()) {
    if (el.closest("[aria-hidden=true], .xterm, :disabled, [aria-disabled=true]") || el.matches("option") || !visibleBox(el)) continue;
    const s = getComputedStyle(el);
    // Background layers from the element out, composited over the page; an image or gradient under it cannot be judged.
    let bg = [0, 0, 0, 0];
    let opacity = 1;
    let judged = true;
    for (let at = el; at; at = at.parentElement) {
      const as = getComputedStyle(at);
      opacity *= parseFloat(as.opacity);
      if (as.backgroundImage && as.backgroundImage !== "none") { judged = false; break; }
      bg = composite(bg, resolveColor(as.backgroundColor));
      if (bg[3] >= 0.999) break;
    }
    if (!judged) continue;
    bg = bg[3] >= 0.999 ? bg : composite(bg, base);
    const fg = resolveColor(s.color);
    fg[3] *= opacity;
    const key = (el.innerText || el.textContent || "").trim();
    const name = describe(el);
    const sig = `${name}|${fg}|${bg}`;
    if (seen.has(sig)) continue;
    seen.add(sig);
    const size = parseFloat(s.fontSize);
    const large = size >= 24 || (size >= 18.66 && parseInt(s.fontWeight, 10) >= 700);
    const body = !large && fg.slice(0, 3).every((v, i) => Math.abs(v - themeText[i]) < 2);
    texts.push({ name, key, fg, bg: [...bg.slice(0, 3), 1], body });
  }
  return contrastFaults(texts);
}

// The rows hover-stable sweeps by default: sidebar sessions and menu items.
const HOVER_ROWS = "[data-session-id], [role=menuitem], [role=menuitemradio], [role=menuitemcheckbox], [role=option]";

/** The rows to sweep, in document order, tagged for hoverSample: their centres, heights and pill items. */
function hoverRowsInPage(selector) {
  document.querySelectorAll("[data-cm-hover]").forEach((el) => el.removeAttribute("data-cm-hover"));
  const els = [...document.querySelectorAll(selector || HOVER_ROWS)].filter((el) => shownEl(el) && visibleBox(el));
  const rows = els.slice(0, 40).map((el, i) => {
    el.setAttribute("data-cm-hover", i);
    const b = visibleBox(el);
    return { name: describe(el), h: el.getBoundingClientRect().height, x: b.x + b.w / 2, y: b.y + b.h / 2, left: b.x, w: b.w };
  });
  return { rows, items: pillItems() };
}

/** Every tagged row's height and the pill items once the hover has drawn: one sample while a row is hovered. */
async function hoverSample(hovered) {
  await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
  const heights = [...document.querySelectorAll("[data-cm-hover]")]
    .sort((a, b) => a.dataset.cmHover - b.dataset.cmHover)
    .map((el) => el.getBoundingClientRect().height);
  return { hovered, heights, items: pillItems() };
}

/** Tagged rows as pill items: drawn as a pill when filled apart from their parent and rounded. */
function pillItems() {
  const lists = new Map();
  return [...document.querySelectorAll("[data-cm-hover]")].map((el) => {
    if (!lists.has(el.parentElement)) lists.set(el.parentElement, lists.size);
    const s = getComputedStyle(el);
    const r = el.getBoundingClientRect();
    const fill = resolveColor(s.backgroundColor);
    const round = ["TopLeft", "TopRight", "BottomLeft", "BottomRight"].some((c) => parseFloat(s[`border${c}Radius`]) > 0);
    return { name: describe(el), group: lists.get(el.parentElement),
      x: r.left, y: r.top, w: r.width, h: r.height, pill: fill[3] > 0.05 && round };
  });
}

/** hover-stable's judgement over the sweep scripts/ui ran. */
function hoverStableFaults(before, samples) {
  const out = [...pillFaults(before.items), ...hoverFaults(before.rows, samples)];
  for (const s of samples) for (const f of pillFaults(s.items)) out.push(`${f} on ${before.rows[s.hovered].name}'s hover`);
  return [...new Set(out)];
}

export {
  coveredFaults, stillFaults, pinnedFaults, floats, coveredInPage,
  interactiveFaults, layoutFaults, parseColor, composite, contrastRatio, contrastFaults, hoverFaults, pillFaults,
  hoverStableFaults, interactiveInPage, layoutInPage, contrastInPage, hoverRowsInPage, hoverSample, CONTRAST, MIN_HIT,
};
