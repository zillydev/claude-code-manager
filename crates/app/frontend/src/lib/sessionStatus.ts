/** What a session shows, as the backend's status machine reads it (`session::status`). */
export type Indicator = "running" | "unread" | "idle";

/**
 * Whether the sidebar paints the unread dot. The open session is only "read"
 * while you can actually see it — in a background window or on another Space it
 * still owes you the dot.
 */
export function showsUnread(indicator: Indicator, isOpen: boolean, windowFocused: boolean): boolean {
  return indicator === "unread" && !(isOpen && windowFocused);
}
