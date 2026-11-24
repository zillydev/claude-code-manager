/** Display helpers for subagent calls: Claude Code's Agent (Task in older sessions) and Antigravity's invoke_subagent,
 *  plus the messages sent to them. Pure. */

export const isAgentTool = (name: string) => name === "Agent" || name === "Task" || name === "invoke_subagent";

export const isSendMessageTool = (name: string) => name === "SendMessage" || name === "send_message";

const str = (v: unknown) => (typeof v === "string" && v !== "" ? v : null);

/** The first of `keys` the input holds as a non-empty string: each CLI spells the same field its own way. */
const pick = (input: Record<string, unknown>, ...keys: string[]) => {
  for (const k of keys) {
    const v = str(input[k]);
    if (v !== null) return v;
  }
  return null;
};

/** The subagents one invoke_subagent call starts together, when it lists them. */
function subagents(input: Record<string, unknown>): Record<string, unknown>[] {
  const list = input.Subagents;
  return Array.isArray(list) ? list.filter((s): s is Record<string, unknown> => !!s && typeof s === "object") : [];
}

/** The prompt the subagent was given, or null when the input has none (it then falls back to JSON). Several
 *  subagents started together read as one section each, headed by its role. */
export function agentPrompt(input: Record<string, unknown>): string | null {
  const own = pick(input, "prompt", "Prompt");
  if (own) return own;
  const parts = subagents(input)
    .map((s) => {
      const prompt = pick(s, "Prompt");
      const role = pick(s, "Role", "TypeName");
      return prompt && role ? `**${role}**\n\n${prompt}` : prompt;
    })
    .filter((p): p is string => p !== null);
  return parts.length ? parts.join("\n\n") : null;
}

const LAUNCH = /^Async agent launched successfully\.[\s\S]*?\bagentId: ([\w-]+)/;
const STARTED = /^Started subagent\b.*\bConversation ID: ([\w-]+)/;

/** The agent id when the result is the async-launch notice, whose rest is instructions to the model. Antigravity's
 *  subagents always start this way, named by their conversation. */
export function asyncLaunchId(resultText: string | null): string | null {
  return resultText ? ((LAUNCH.exec(resultText) ?? STARTED.exec(resultText))?.[1] ?? null) : null;
}

export const launchLine = (id: string) => `launched in background · agent ${id}`;

/** What a subagent call is for, in the caller's words. */
export const agentDescription = (input: Record<string, unknown>) =>
  pick(input, "description", "Description", "Role") ?? pick(subagents(input)[0] ?? {}, "Role");

/** Short labels for how the agent runs: its type, model, effort, isolation, and whether it ran in the background.
 *  `ranAt` is the effort its transcript recorded, which beats the one requested. */
export function agentChips(input: Record<string, unknown>, resultText: string | null, ranAt?: string): string[] {
  const chips = [
    pick(input, "subagent_type", "TypeName"),
    pick(input, "model", "Model"),
    ranAt ?? pick(input, "effort", "Effort"),
    pick(input, "isolation", "Workspace"),
  ];
  if (input.run_in_background === true || asyncLaunchId(resultText)) chips.push("background");
  return chips.filter((c): c is string => c !== null);
}

/** Whether a call's header summary is text its body doesn't repeat (an Agent's description, a message's summary),
 *  so find must search the header for it. */
export function summaryIsOwn(name: string, input: Record<string, unknown>): boolean {
  if (isAgentTool(name)) return agentDescription(input) !== null;
  return isSendMessageTool(name) && pick(input, "summary", "Summary") !== null;
}

/** What a message to an agent said; older Claude Code also kept a truncated copy in `content`. */
export function sendMessageBody(input: Record<string, unknown>): string | null {
  return pick(input, "message", "content", "Message", "Content");
}

export const sendMessageTo = (input: Record<string, unknown>) => pick(input, "to", "recipient", "Recipient");

/** A send receipt as its one human line: Claude Code's JSON (`{"success":true,"message":"Resuming agent …",…}`), or
 *  for Antigravity's send_message the single plain line it writes. */
export function sendReceipt(resultText: string, name = "SendMessage"): string | null {
  try {
    const r = JSON.parse(resultText);
    return r && typeof r === "object" && typeof r.message === "string" ? r.message : null;
  } catch {
    const line = resultText.trim();
    return name === "send_message" && line && !line.includes("\n") ? line : null;
  }
}

/** A define_subagent call: the subagent's name, what it is for, then the system prompt it runs under. */
export function defineSubagentBody(input: Record<string, unknown>): string | null {
  const name = str(input.name);
  if (!name) return null;
  const lines = [`Defines subagent \`${name}\``];
  const description = str(input.description);
  if (description) lines.push(`*${description}*`);
  const grants = [
    input.enable_write_tools === true ? "write tools" : null,
    input.enable_mcp_tools === true ? "MCP tools" : null,
    input.enable_subagent_tools === true ? "its own subagents" : null,
  ].filter((g): g is string => g !== null);
  if (grants.length) lines.push(`**Allowed** ${grants.join(", ")}`);
  const prompt = str(input.system_prompt);
  if (prompt) lines.push(prompt);
  return lines.join("\n\n");
}

/** A swarm call by the task it hands out, or null when it names none. */
export function swarmBody(input: Record<string, unknown>): string | null {
  const prompt = pick(input, "Prompt", "prompt");
  const description = pick(input, "Description", "description");
  return prompt && description ? `*${description}*\n\n${prompt}` : (prompt ?? description);
}

/** Task notifications whose result is a report written in markdown; a shell or MCP task's stays raw. */
export const proseTask = (summary: string) => /^(Agent|Dynamic workflow|Workflow) /.test(summary);
