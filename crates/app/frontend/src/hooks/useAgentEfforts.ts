import { createContext, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { RenderedTurn } from "../types";
import { isAgentTool } from "../lib/agentCall";
import type { SessionNames } from "../lib/sessionNames";

type Efforts = ReadonlyMap<string, string>;
const NONE: Efforts = new Map();

/** The effort each Agent call's subagent ran at, by tool call id. */
export const AgentEffortsContext = createContext<Efforts>(NONE);

/** Names for the ids the session's calls pass around (`sessionNames`). */
export const SessionNamesContext = createContext<SessionNames>({ background: new Map(), tasks: new Map() });

function agentCallIds(turns: RenderedTurn[]): string[] {
  const ids: string[] = [];
  for (const t of turns) {
    if (t.type !== "assistant") continue;
    for (const b of t.blocks) if (b.type === "tool_call" && isAgentTool(b.name)) ids.push(b.id);
  }
  return ids;
}

/** Reads the subagents' own transcripts, again on each new turn while a subagent has yet to write its first line. */
export function useAgentEfforts(sourcePath: string, turns: RenderedTurn[]): Efforts {
  const [got, setGot] = useState<{ path: string; efforts: Efforts }>({ path: sourcePath, efforts: NONE });
  const efforts = got.path === sourcePath ? got.efforts : NONE;
  const ids = useMemo(() => agentCallIds(turns), [turns]);
  const missing = ids.some((id) => !efforts.has(id));
  useEffect(() => {
    if (!missing) return;
    let live = true;
    invoke<Record<string, string>>("agent_efforts", { filePath: sourcePath })
      .then((r) => {
        if (live) setGot({ path: sourcePath, efforts: new Map(Object.entries(r)) });
      })
      .catch((e) => console.error("agent_efforts failed:", e));
    return () => {
      live = false;
    };
  }, [sourcePath, turns, missing]);
  return efforts;
}
