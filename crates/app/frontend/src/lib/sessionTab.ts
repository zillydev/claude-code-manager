export type SessionTab = "manager" | "terminal";

/** The tab an open lands on. A jump to a message shows the transcript that holds it. Otherwise the open session
 *  keeps its tab, and another one returns to the tab it was last left on, except that a Terminal whose claude isn't
 *  running falls back to Manager, since showing it would start `claude --resume`. */
export function tabOnOpen(o: {
  current: SessionTab;
  jump: boolean;
  sameSession: boolean;
  remembered: SessionTab | undefined;
  terminalLive: boolean;
}): SessionTab {
  if (o.jump) return "manager";
  if (o.sameSession) return o.current;
  if (!o.terminalLive) return "manager";
  return o.remembered ?? o.current;
}
