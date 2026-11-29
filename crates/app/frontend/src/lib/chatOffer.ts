/** Where the composer is offered, and where a new session starts. Pure. */
import type { Provider } from "../types";
import { providerOf } from "./provider";
import type { SessionTab } from "./sessionTab";

/** Chat is opt-in (Settings → Chat pane) and drives Claude Code alone: agy has no headless mode. A frozen branch view
 *  has no live tail, so nothing sent from it could be shown, and a session whose file is gone with no folder to start
 *  in has nowhere to run. */
export function chatOffered(
  t: { provider?: Provider; branchUuid?: string | null; cwd?: string | null; fileMissing: boolean },
  enabled: boolean,
): boolean {
  if (!enabled) return false;
  if (providerOf(t) !== "claude") return false;
  if (t.branchUuid) return false;
  return !(t.fileMissing && !t.cwd);
}

/** A new session starts from the composer when chat is offered for it; otherwise in the Terminal tab, which starts
 *  the CLI. */
export const newSessionTab = (p: Provider, chatEnabled: boolean): SessionTab =>
  chatEnabled && p === "claude" ? "manager" : "terminal";
