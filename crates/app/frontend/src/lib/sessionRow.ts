/** A sidebar row's attributes: its session, and `aria-current` on the open one, which the chat checks read. */
export function sessionRowMarks(id: string, activeId: string | null) {
  return { "data-session-id": id, "aria-current": id === activeId ? ("true" as const) : undefined };
}
