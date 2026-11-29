// Page side of scripts/pane and chat-checks.sh, injected after scripts/ui-page's code (pane_lib.page_code), whose
// rowKindOf, rowKey and describe it uses, so a row here is what the frames log and the checks call one.

const PANE_ROW = "[data-seg-id], [data-chat-block], [data-chat-prompt]";
const PANE_CARDS = ["question", "error", "refusal", "output", "working", "blocked"];
const paneScroller = () => document.querySelector(".no-native-scrollbar.overflow-y-auto") || document.scrollingElement;
const paneBox = (r) => [r.left, r.top, r.width, r.height].map((v) => Math.round(v * 10) / 10);
const paneShown = (el) => el.checkVisibility({ opacityProperty: true, visibilityProperty: true });
const paneInView = (r) => r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth && (r.width || r.height);

/** The contract's rows: every top-level row drawn, with `inview` and `content`, its box in the transcript's content
 * (so scrolling does not move it); then the composer, the cards and the controls floating over the pane, in view. */
function paneRows() {
  const sc = paneScroller();
  const top = sc === document.scrollingElement ? 0 : sc.getBoundingClientRect().top;
  const rows = [...document.querySelectorAll(PANE_ROW)]
    .filter((el) => !el.parentElement.closest(PANE_ROW) && paneShown(el))
    .map((el) => [el, el.getBoundingClientRect()])
    .filter(([, r]) => r.width || r.height)
    .map(([el, r]) => ({
      kind: rowKindOf(el),
      key: rowKey(el),
      box: paneBox(r),
      inview: !!paneInView(r),
      content: paneBox({ left: r.left, top: r.top - top + sc.scrollTop, width: r.width, height: r.height }),
    }));
  const c = document.querySelector("[data-chat-composer]");
  const box = c?.querySelector("textarea");
  const composer = c && {
    kind: "composer",
    key: (box ? box.value : rowKey(c)).replace(/\s+/g, " ").trim().slice(0, 80),
    box: paneBox(c.getBoundingClientRect()),
  };
  const cards = PANE_CARDS.flatMap((kind) =>
    [...document.querySelectorAll(`[data-chat-${kind}]`)]
      .filter((el) => paneShown(el) && paneInView(el.getBoundingClientRect()))
      .map((el) => ({ kind, key: rowKey(el), box: paneBox(el.getBoundingClientRect()) })),
  );
  const outOfFlow = (el) => {
    for (let at = el; at && at !== document.body; at = at.parentElement) {
      if (["fixed", "absolute", "sticky"].includes(getComputedStyle(at).position)) return true;
      if (at !== el && /(auto|scroll)/.test(getComputedStyle(at).overflowY)) return false;
    }
    return false;
  };
  const floats = [...document.querySelectorAll("button, a[href], [role=button]")]
    .filter((el) => paneShown(el) && outOfFlow(el) && paneInView(el.getBoundingClientRect()))
    .map((el) => ({ kind: "float", key: describe(el), box: paneBox(el.getBoundingClientRect()) }));
  return { rows, composer: composer || null, cards, floats };
}

/** Resolves true once the window is w x h (when given), fonts are in and the layout held for three frames;
 * false when it did not within `ms`. */
async function paneSettle(w = 0, h = 0, ms = 5000) {
  await document.fonts.ready;
  const sc = paneScroller();
  const composer = () => document.querySelector("[data-chat-composer]")?.getBoundingClientRect();
  const sig = () =>
    JSON.stringify([innerWidth, innerHeight, sc.scrollTop, sc.scrollHeight, composer()?.top, composer()?.height,
      document.querySelectorAll(PANE_ROW).length]);
  const t0 = performance.now();
  let last = sig();
  let still = 0;
  while (still < 3 || (w && innerWidth !== w) || (h && innerHeight !== h)) {
    await new Promise((r) => requestAnimationFrame(r));
    const now = sig();
    still = now === last ? still + 1 : 0;
    last = now;
    if (performance.now() - t0 > ms) return false;
  }
  return true;
}

/** Live tool cards, as `data-chat-block="tool"` marks their names: the name as the label, and the name with the
 * summary after it as the text, which is what the card shows. */
function paneToolBlocks() {
  return [...document.querySelectorAll('[data-chat-block="tool"][data-chat-live]')].map((el) => ({
    label: el.textContent.trim(),
    text: `${el.textContent} ${el.nextElementSibling?.textContent ?? ""}`,
  }));
}

/** Whether `sid` is the session the window shows: its row's `aria-current`, or, on a sidebar without it, the
 * accent rail only the open row carries. */
function paneOpen(sid) {
  const row = document.querySelector(`[data-session-id="${sid}"]`);
  if (!row) return false;
  if (document.querySelector("[data-session-id][aria-current]")) return !!row.getAttribute("aria-current");
  const rail = getComputedStyle(row).borderLeftColor;
  return rail !== "rgba(0, 0, 0, 0)" && rail !== "transparent";
}

/** Whether a turn is running in the open session: Stop or anything in the live area. */
function paneBusy() {
  return !!document.querySelector("[data-chat-stop], [data-chat-prompt][data-chat-live], [data-chat-block][data-chat-live], [data-chat-working]");
}

/** The transcript scrolled to its end, settled. */
async function paneToBottom() {
  const sc = paneScroller();
  sc.scrollTop = sc.scrollHeight;
  return paneSettle();
}

export { paneRows, paneSettle, paneToolBlocks, paneOpen, paneBusy, paneToBottom };
