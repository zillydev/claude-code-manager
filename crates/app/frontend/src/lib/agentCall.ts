/** Display helpers for Agent tool calls, named Task in older sessions. Pure. */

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
