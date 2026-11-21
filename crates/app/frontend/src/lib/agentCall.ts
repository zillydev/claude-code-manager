/** Display helpers for Agent tool calls, named Task in older sessions. Pure. */
import type { RenderedTurn } from "../types";

export const isAgentTool = (name: string) => name === "Agent" || name === "Task";

/** The prompt the subagent was given, or null when the input has none (it then falls back to JSON). */
export function agentPrompt(input: Record<string, unknown>): string | null {
  return typeof input.prompt === "string" && input.prompt !== "" ? input.prompt : null;
}

const LAUNCH = /^Async agent launched successfully\.[\s\S]*?\bagentId: ([\w-]+)/;

/** The agent id when the result is the async-launch notice, whose rest is instructions to the model. */
export function asyncLaunchId(resultText: string | null): string | null {
  return resultText ? (LAUNCH.exec(resultText)?.[1] ?? null) : null;
}

export const launchLine = (id: string) => `launched in background · agent ${id}`;

const str = (v: unknown) => (typeof v === "string" && v !== "" ? v : null);

/** Short labels for how the agent runs: its type, model, effort, isolation, and whether it ran in the background.
 *  `ranAt` is the effort its transcript recorded, which beats the one requested. */
export function agentChips(input: Record<string, unknown>, resultText: string | null, ranAt?: string): string[] {
  const chips = [str(input.subagent_type), str(input.model), ranAt ?? str(input.effort), str(input.isolation)];
  if (input.run_in_background === true || asyncLaunchId(resultText)) chips.push("background");
  return chips.filter((c): c is string => c !== null);
}

/** Whether a call's header summary is text its body doesn't repeat (an Agent's description, a message's summary),
 *  so find must search the header for it. */
export function summaryIsOwn(name: string, input: Record<string, unknown>): boolean {
  return isAgentTool(name) ? str(input.description) !== null : name === "SendMessage" && str(input.summary) !== null;
}

/** What a SendMessage call said; older Claude Code also kept a truncated copy in `content`. */
export function sendMessageBody(input: Record<string, unknown>): string | null {
  return str(input.message) ?? str(input.content);
}

export const sendMessageTo = (input: Record<string, unknown>) => str(input.to) ?? str(input.recipient);

/** A SendMessage receipt (`{"success":true,"message":"Resuming agent …",…}`) as its one human line. */
export function sendReceipt(resultText: string): string | null {
  try {
    const r = JSON.parse(resultText);
    return r && typeof r === "object" && typeof r.message === "string" ? r.message : null;
  } catch {
    return null;
  }
}

/** Each background agent's id → the description of the Agent call that launched it, to name a message's recipient. */
export function agentNames(turns: RenderedTurn[]): Map<string, string> {
  const names = new Map<string, string>();
  for (const t of turns) {
    if (t.type !== "assistant") continue;
    for (const b of t.blocks) {
      if (b.type !== "tool_call" || !isAgentTool(b.name)) continue;
      const id = asyncLaunchId(b.result?.text ?? null);
      const desc = str(b.input_full.description);
      if (id && desc) names.set(id, desc);
    }
  }
  return names;
}

/** Task notifications whose result is a report written in markdown; a shell or MCP task's stays raw. */
export const proseTask = (summary: string) => /^(Agent|Dynamic workflow) /.test(summary);
