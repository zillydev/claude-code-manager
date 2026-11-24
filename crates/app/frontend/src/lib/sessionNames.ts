/** Names for the ids a session's tool calls pass around, read from the calls that minted them. Pure. */
import type { RenderedTurn } from "../types";
import { agentDescription, asyncLaunchId, isAgentTool } from "./agentCall";
import { isBashTool } from "./bashBody";
import { isWorkflowTool } from "./workflowCall";

export interface SessionNames {
  /** A background task's id (agent, shell command, workflow) → what it runs. */
  background: Map<string, string>;
  /** A TaskCreate task's number → its subject. */
  tasks: Map<string, string>;
}

const str = (v: unknown) => (typeof v === "string" && v !== "" ? v : null);
const firstLine = (s: string) => s.split("\n")[0];

// A shell command reaches the background three ways: asked to, outran its timeout, or the user pressed ctrl+b.
const BACKGROUNDED =
  /^Command (?:running in background with ID: |did not complete within its \d+s timeout and was moved to the background \(ID: |was manually backgrounded by user with ID: )(\w+)/;

// Antigravity's wording, once a command outlasts the wait it was given.
const AGY_BACKGROUNDED = /^The command is still running in the background as (task-\d+)/m;

export function sessionNames(turns: RenderedTurn[]): SessionNames {
  const background = new Map<string, string>();
  const tasks = new Map<string, string>();
  for (const t of turns) {
    if (t.type !== "assistant") continue;
    for (const b of t.blocks) {
      if (b.type !== "tool_call") continue;
      const text = b.result?.text ?? "";
      const input = b.input_full;
      if (isAgentTool(b.name)) {
        const id = asyncLaunchId(text);
        const desc = agentDescription(input);
        if (id && desc) background.set(id, desc);
      } else if (isBashTool(b.name)) {
        const id = (BACKGROUNDED.exec(text) ?? AGY_BACKGROUNDED.exec(text))?.[1];
        const what = str(input.description) ?? str(input.toolSummary) ?? str(input.command) ?? str(input.CommandLine);
        if (id && what) background.set(id, firstLine(what));
      } else if (isWorkflowTool(b.name)) {
        const id = /^Workflow launched in background\. Task ID: (\w+)/.exec(text)?.[1];
        if (id && b.input_summary) background.set(id, b.input_summary);
      } else if (b.name === "TaskCreate") {
        const m = /^Task #(\d+) created successfully: (.+)$/m.exec(text);
        if (m) tasks.set(m[1], m[2]);
      }
    }
  }
  return { background, tasks };
}
