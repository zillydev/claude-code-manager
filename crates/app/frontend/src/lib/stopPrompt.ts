import type { Provider } from "../types";
import { providerOf } from "./provider";

/** What is about to stop a session a CLI is working in. */
export type StopKind = "close" | "quit" | "terminal" | "takeover" | "delete";

const RESUMABLE = "The session can be resumed, but the work in progress is lost.";

/** How the confirmation names the act — `<action> stops it mid-turn. <after>` over a `<confirm>` button. A delete
 *  says what becomes of every session in `deleteTargets`, the working ones and the rest. */
export function stopWording(
  kind: StopKind,
  deleteTargets: { provider?: Provider }[] = [],
): { action: string; confirm: string; after: string } {
  switch (kind) {
    case "close":
      return { action: "Closing this window", confirm: "Close anyway", after: RESUMABLE };
    case "quit":
      return { action: "Quitting", confirm: "Quit anyway", after: RESUMABLE };
    case "terminal":
      return { action: "Closing its terminal", confirm: "Close anyway", after: RESUMABLE };
    case "takeover":
      return { action: "Opening it here", confirm: "Open here anyway", after: RESUMABLE };
    case "delete":
      return { action: "Deleting", confirm: "Delete anyway", after: deleteAfter(deleteTargets) };
  }
}

const LOST = "the work in progress is lost.";

/** Claude Code's sessions go to the trash; Antigravity CLI keeps none, so its sessions are deleted for good. */
function deleteAfter(targets: { provider?: Provider }[]): string {
  const permanent = targets.filter((s) => providerOf(s) === "agy").length;
  const one = targets.length <= 1;
  if (permanent === 0) return `${one ? "The session moves" : "The sessions move"} to the trash, and ${LOST}`;
  if (permanent === targets.length) return `${one ? "It is" : "They are"} deleted permanently, and ${LOST}`;
  return `Claude Code sessions move to the trash, Antigravity CLI sessions are deleted permanently, and ${LOST}`;
}

const PERMANENT = "Antigravity CLI keeps no trash: this cannot be undone";
const MIXED = "Claude Code sessions move to the trash; Antigravity CLI sessions are deleted permanently";

/** A delete action's label before and after its first click, and a tooltip when any of `targets` is deleted for good. */
export function deleteLabels(targets: { provider?: Provider }[]): { idle: string; armed: string; title?: string } {
  const n = targets.length;
  const k = targets.filter((s) => providerOf(s) === "agy").length;
  if (n === 1) return k ? { idle: "Delete", armed: "Confirm permanent delete", title: PERMANENT } : { idle: "Delete", armed: "Confirm delete" };
  if (k === 0) return { idle: `Delete ${n} sessions`, armed: `Confirm delete ${n}` };
  if (k === n) return { idle: `Delete ${n} permanently`, armed: `Confirm permanent delete (${n})`, title: PERMANENT };
  return { idle: `Delete ${n} (${k} permanent)`, armed: `Confirm delete ${n} (${k} permanent)`, title: MIXED };
}
