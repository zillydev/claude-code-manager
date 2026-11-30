/**
 * Calls `onResize` whenever the scroller or one of its children changes size. Observing the scroller alone misses
 * content that grows inside it (an image decoding, a tool result expanding), which changes its scrollHeight but not
 * its box. Children added later are observed as they arrive. Returns a stop.
 */
export function observeContentResize(scroller: HTMLElement, onResize: () => void): () => void {
  const ro = new ResizeObserver(onResize);
  ro.observe(scroller);
  for (const child of scroller.children) ro.observe(child);
  const mo = new MutationObserver((records) => {
    for (const r of records) {
      r.addedNodes.forEach((n) => n instanceof Element && ro.observe(n));
      r.removedNodes.forEach((n) => n instanceof Element && ro.unobserve(n));
    }
  });
  mo.observe(scroller, { childList: true });
  return () => {
    mo.disconnect();
    ro.disconnect();
  };
}
