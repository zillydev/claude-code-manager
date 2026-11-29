export const SIDEBAR_MIN = 200;
export const SIDEBAR_MAX = 600;
/** What the drag handle and session pane keep together: config's width is shared by every window,
 *  so a small window caps it instead of rewriting it. */
export const PANE_MIN = 400;

/** The sidebar's width in a window this wide, for a wanted (saved or dragged-to) width. */
export function sidebarWidthFor(want: number, windowWidth: number): number {
  return Math.max(SIDEBAR_MIN, Math.min(want, SIDEBAR_MAX, windowWidth - PANE_MIN));
}

/** The width to save for a drag to `dragged` from a saved `saved`: a drag that reaches this window's
 *  cap keeps a wider saved width, so a nudge in a small window doesn't shrink every window. */
export function draggedWidth(dragged: number, saved: number, windowWidth: number): number {
  const shown = sidebarWidthFor(dragged, windowWidth);
  return shown < sidebarWidthFor(SIDEBAR_MAX, windowWidth) ? shown : Math.max(shown, saved);
}
