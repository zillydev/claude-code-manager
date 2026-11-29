// The composer draws its own caret and selection: WebKit's span the whole line box, which the system font puts mostly
// above the letters, and a selected line break fills to the box's right edge.

/** The caret's height and how far its middle sits above the baseline, in ems: centred on the capitals, as Safari's is. */
export const CARET_HEIGHT_EM = 1.2;
export const CARET_CENTRE_EM = 0.36;

export interface CaretPlace {
  /** The caret's baseline and left edge inside the text, as a mirror of the box lays it out. */
  baseline: number;
  left: number;
  fontSize: number;
  scrollTop: number;
  scrollLeft: number;
  /** The box's visible text area, top and bottom, to hide a caret scrolled out of it. */
  viewTop: number;
  viewBottom: number;
}

/** Where to draw the caret in the box's coordinates, or null when it is scrolled out of view. */
export function caretRect(p: CaretPlace): { left: number; top: number; height: number } | null {
  const height = CARET_HEIGHT_EM * p.fontSize;
  const top = p.baseline - CARET_CENTRE_EM * p.fontSize - height / 2 - p.scrollTop;
  if (top + height <= p.viewTop || top >= p.viewBottom) return null;
  return { left: p.left - p.scrollLeft, top, height };
}

export interface SelectedLine {
  /** A line's selected fragment: its left edge and width, and its baseline, inside the text. */
  left: number;
  width: number;
  baseline: number;
}

export interface Band {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** One band per selected line, the line's height so they join, centred on the letters as the caret is; a selected empty
 *  line is a small block, and a band is clipped to the box's visible area. */
export function selectionBands(
  lines: SelectedLine[],
  v: { fontSize: number; lineHeight: number; scrollTop: number; scrollLeft: number; viewTop: number; viewBottom: number },
): Band[] {
  const out: Band[] = [];
  for (const l of lines) {
    const top = l.baseline - CARET_CENTRE_EM * v.fontSize - v.lineHeight / 2 - v.scrollTop;
    const from = Math.max(top, v.viewTop);
    const to = Math.min(top + v.lineHeight, v.viewBottom);
    if (to <= from) continue;
    out.push({ left: l.left - v.scrollLeft, top: from, width: Math.max(l.width, 0.3 * v.fontSize), height: to - from });
  }
  return out;
}

const COPIED = [
  "boxSizing", "width", "paddingTop", "paddingRight", "paddingBottom", "paddingLeft", "borderTopWidth", "borderRightWidth",
  "borderBottomWidth", "borderLeftWidth", "borderStyle", "fontFamily", "fontSize", "fontWeight", "fontStyle", "letterSpacing",
  "lineHeight", "textTransform", "wordSpacing", "tabSize", "overflowWrap", "wordBreak",
] as const;

let mirror: HTMLDivElement | null = null;

function layOut(ta: HTMLTextAreaElement): { mirror: HTMLDivElement; style: CSSStyleDeclaration } {
  if (!mirror) {
    mirror = document.createElement("div");
    mirror.setAttribute("aria-hidden", "true");
    Object.assign(mirror.style, { position: "absolute", top: "0", left: "-9999px", visibility: "hidden", whiteSpace: "pre-wrap" });
    document.body.appendChild(mirror);
  }
  const style = getComputedStyle(ta);
  for (const k of COPIED) mirror.style[k] = style[k];
  mirror.style.width = `${ta.offsetWidth}px`;
  return { mirror, style };
}

/** A zero-size inline block sits on the baseline, so its top is the line's baseline. */
function baselineMarker(): HTMLSpanElement {
  const m = document.createElement("span");
  Object.assign(m.style, { display: "inline-block", width: "0", height: "0" });
  return m;
}

const view = (ta: HTMLTextAreaElement, style: CSSStyleDeclaration) => ({
  fontSize: parseFloat(style.fontSize),
  scrollTop: ta.scrollTop,
  scrollLeft: ta.scrollLeft,
  viewTop: ta.offsetTop,
  viewBottom: ta.offsetTop + ta.clientHeight,
});

/** The caret's baseline and left edge inside the box's text, from a hidden copy of its layout. */
function caretInText(ta: HTMLTextAreaElement): { baseline: number; left: number; style: CSSStyleDeclaration } {
  const { mirror: m, style } = layOut(ta);
  const at = ta.selectionEnd;
  const marker = baselineMarker();
  m.replaceChildren(document.createTextNode(ta.value.slice(0, at)), marker, document.createTextNode(ta.value.slice(at) || " "));
  return { baseline: marker.offsetTop, left: marker.offsetLeft, style };
}

/** Places the caret in the box's coordinates, or null when it is scrolled out of view. */
export function measureCaret(ta: HTMLTextAreaElement): { left: number; top: number; height: number } | null {
  const { baseline, left, style } = caretInText(ta);
  return caretRect({ baseline: ta.offsetTop + baseline, left: ta.offsetLeft + left, ...view(ta, style) });
}

/** The scrollTop that brings the caret's line, `top` to `bottom` in the text, into a view `height` tall at `scrollTop`. */
export function revealedScrollTop(line: { top: number; bottom: number }, scrollTop: number, height: number): number {
  if (line.bottom > scrollTop + height) return line.bottom - height;
  if (line.top < scrollTop) return line.top;
  return scrollTop;
}

/** Scrolls the box so the caret's line shows: the box scrolls to it as typing does, but not when it shrinks. */
export function revealCaret(ta: HTMLTextAreaElement): void {
  const { baseline, style } = caretInText(ta);
  const lineHeight = parseFloat(style.lineHeight);
  const middle = baseline - CARET_CENTRE_EM * parseFloat(style.fontSize);
  const line = { top: middle - lineHeight / 2, bottom: middle + lineHeight / 2 };
  const top = revealedScrollTop(line, ta.scrollTop, ta.clientHeight);
  if (top !== ta.scrollTop) ta.scrollTop = top;
}

/** The bands for the box's selection, from the selected text's line fragments in the hidden copy. */
export function measureSelection(ta: HTMLTextAreaElement): Band[] {
  const { mirror: m, style } = layOut(ta);
  const sel = document.createElement("span");
  sel.textContent = ta.value.slice(ta.selectionStart, ta.selectionEnd);
  // A line of its own after the text holds a letter and a baseline marker: where a fragment's baseline sits inside it.
  const probe = document.createElement("span");
  const probeBase = baselineMarker();
  probe.append("x", probeBase);
  m.replaceChildren(document.createTextNode(ta.value.slice(0, ta.selectionStart)), sel,
    document.createTextNode(ta.value.slice(ta.selectionEnd)), document.createTextNode("\n"), probe);
  const origin = m.getBoundingClientRect();
  const ascent = probeBase.offsetTop - (probe.getBoundingClientRect().top - origin.top);
  const lines = [...sel.getClientRects()].map((r) => ({
    left: ta.offsetLeft + r.left - origin.left,
    width: r.width,
    baseline: ta.offsetTop + r.top - origin.top + ascent,
  }));
  return selectionBands(lines, { ...view(ta, style), lineHeight: parseFloat(style.lineHeight) });
}
