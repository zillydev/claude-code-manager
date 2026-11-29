export type HostKind = "terminal" | "chat";

/** Why a Terminal tab is not showing a terminal it runs. */
export type Blocked =
  | { kind: "busy"; owner: string | null; host: HostKind | null }
  /** A process outside the app holds this agy session. */
  | { kind: "external" }
  /** Its host is still stopping; it reopens once released. */
  | { kind: "closing"; host: HostKind | null };

/** A tab's block once its session's host starts stopping: one waiting on that host now waits for it to exit. */
export function onHostClosing(blocked: Blocked | null, host: HostKind): Blocked | null {
  return blocked?.kind === "busy" ? { kind: "closing", host } : blocked;
}
