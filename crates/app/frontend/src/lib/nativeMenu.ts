/** Suppresses WKWebView's own context menu (its only item here is Reload), so the surfaces that do have a menu own
 *  the gesture and the ones that don't stay quiet. Editable fields keep it: that is where Cut / Copy / Paste and
 *  dictation live, and nothing custom would improve on it. */
export function keepNativeMenuToFields(e: { target: EventTarget | null; preventDefault: () => void }) {
  const el = e.target as Element | null;
  if (el?.closest?.("input, textarea, [contenteditable='true']")) return;
  e.preventDefault();
}
