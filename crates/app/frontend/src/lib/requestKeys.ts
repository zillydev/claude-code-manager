// The box's keys while Claude waits on a request.

import { imeKey, type KeyLike } from "./chatKeys";
import { waitingLine, type CardInput, type CardRequest } from "./requestCard";

export type BoxKey = KeyLike & { timeStamp: number; repeat: boolean };

const CARD_KEYS = ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", " "] as const;
type CardKey = (typeof CARD_KEYS)[number];

/** What a keydown in the box does to the waiting request; null leaves it to the next step. Pure. */
export function requestKey(
  e: BoxKey,
  box: { text: string; menuOpen: boolean; confirming: boolean },
  request: CardRequest | undefined,
): CardInput | "swallow" | { refusal: string } | null {
  if (!request || box.menuOpen || imeKey(e)) return null;
  const empty = box.text.trim() === "";
  const plain = !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;
  const at = e.timeStamp;
  if (e.key === "Enter") {
    if (plain) {
      if (e.repeat) return "swallow";
      return empty ? { kind: "key", key: "Enter", at } : { kind: "box", text: box.text, confirming: box.confirming, at };
    }
    const ctrlOnly = e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey;
    return ctrlOnly && !empty ? { refusal: waitingLine(request) } : null;
  }
  if (plain && empty && (CARD_KEYS as readonly string[]).includes(e.key)) return { kind: "key", key: e.key as CardKey, at };
  // A digit, bare or with ⌥, is always the box's: nothing in the box picks in one key.
  return null;
}
