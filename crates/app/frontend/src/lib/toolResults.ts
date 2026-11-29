// Back-fill for the live tail: a slow tool's result arrives in a later tail
// batch than its call, so the already-rendered tool_call block sits at
// "(no result)". The backend emits the batch's tool_results as
// `session-tool-results`; this patches them into the transcript by id.

import type { FileChanges, Provider, RenderedImage, RenderedTurn } from "../types";

export interface ToolResultUpdate {
  tool_use_id: string;
  text: string;
  is_error: boolean;
  images?: RenderedImage[];
  file_changes?: FileChanges;
  /** Overwrites the result the call shows: an agy command backgrounded at RUNNING that has since finished. */
  replace?: boolean;
}

/**
 * Attach `updates` to any tool_call block that matches by id and has no result
 * yet. Blocks already carrying a result (same-batch pairing) are left alone, so
 * a re-delivered result can never overwrite one, unless the update says `replace`. Returns the SAME array when
 * nothing matched, so callers can skip a pointless re-render.
 */
export function patchToolResults(
  turns: RenderedTurn[],
  updates: ToolResultUpdate[],
): RenderedTurn[] {
  if (updates.length === 0) return turns;
  const byId = new Map(updates.map((u) => [u.tool_use_id, u]));
  let changed = false;
  const next = turns.map((t) => {
    if (t.type !== "assistant") return t;
    let turnChanged = false;
    const blocks = t.blocks.map((b) => {
      if (b.type === "tool_call") {
        const u = byId.get(b.id);
        if (u && (!b.result || u.replace)) {
          turnChanged = true;
          return {
            ...b,
            result: { text: u.text, is_error: u.is_error, images: u.images, file_changes: u.file_changes },
          };
        }
      }
      return b;
    });
    if (turnChanged) {
      changed = true;
      return { ...t, blocks };
    }
    return t;
  });
  return changed ? next : turns;
}

type AssistantTurn = Extract<RenderedTurn, { type: "assistant" }>;

const hasText = (t: AssistantTurn) => t.blocks.some((b) => b.type === "text");

/** `next` taken into the reply `prev`, by the whole render's rule (`render.rs`' `push_turn`). */
function continueReply(prev: AssistantTurn, next: AssistantTurn): AssistantTurn {
  const edit = !hasText(prev) && hasText(next);
  return {
    ...prev,
    blocks: [...prev.blocks, ...next.blocks],
    uuids: [...prev.uuids, ...next.uuids],
    message_ids: [...(prev.message_ids ?? []), ...(next.message_ids ?? [])],
    fork_uuid: next.fork_uuid,
    fork_index: next.fork_index,
    edit_uuid: edit ? next.edit_uuid : prev.edit_uuid,
    edit_index: edit ? next.edit_index : prev.edit_index,
    model: prev.model ?? next.model,
    effort: prev.effort ?? next.effort,
  };
}

/**
 * Append live-tailed turns. In a Claude Code session an assistant turn after an assistant turn is the same reply, as
 * the whole render keeps it; in an agy session one carrying the shown last turn's `uuid` continues it (a reply going
 * on after its tool ran). A command's output joins its command just before it. A compaction freezes every turn before it.
 */
export function appendTurns(turns: RenderedTurn[], incoming: RenderedTurn[], provider: Provider): RenderedTurn[] {
  if (incoming.length === 0) return turns;
  let out = [...turns];
  for (const t of incoming) {
    const last = out[out.length - 1];
    if (t.type === "assistant" && last?.type === "assistant" && provider === "claude") {
      out[out.length - 1] = continueReply(last, t);
      continue;
    }
    if (t.type === "assistant" && last?.type === "assistant" && last.uuid === t.uuid) {
      const seen = new Set(last.uuids);
      out[out.length - 1] = {
        ...last,
        blocks: [...last.blocks, ...t.blocks],
        uuids: [...last.uuids, ...t.uuids.filter((u) => !seen.has(u))],
        fork_uuid: t.fork_uuid,
      };
      continue;
    }
    if (t.type === "command_output" && last?.type === "command" && last.output === undefined && last.uuids[0] === t.parent) {
      out[out.length - 1] = { ...last, output: t.text, uuids: [...last.uuids, ...t.uuids] };
      continue;
    }
    if (t.type === "compaction") {
      out = out.map((x) => ((x.type === "user" || x.type === "assistant") && x.editable ? { ...x, editable: false } : x));
    }
    out.push(t);
  }
  return out;
}
