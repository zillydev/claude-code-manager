/** Which tool calls read as prose or one line instead of JSON: one table for the renderer and find alike. Pure. */
import type { ToolCallResult } from "../types";

const str = (v: unknown) => (typeof v === "string" && v !== "" ? v : null);
import {
  agentPrompt,
  asyncLaunchId,
  defineSubagentBody,
  isAgentTool,
  isSendMessageTool,
  launchLine,
  sendMessageBody,
  sendReceipt,
  swarmBody,
} from "./agentCall";
import { isWorkflowTool, workflowLaunchLine, workflowMarkdown } from "./workflowCall";
import {
  createdTaskId,
  manageTaskBody,
  scheduleBody,
  updateStepsBody,
  parseTaskOutput,
  skillBody,
  skillLine,
  taskCreateBody,
  taskOutputBody,
  taskOutputLine,
  taskStopId,
  taskStopLine,
  taskUpdateBody,
} from "./taskCalls";

/** A call's input as markdown, or null to keep its own view. */
export function proseInput(name: string, input: Record<string, unknown>): string | null {
  if (isAgentTool(name)) return agentPrompt(input);
  if (isSendMessageTool(name)) return sendMessageBody(input);
  if (isWorkflowTool(name)) return workflowMarkdown(input);
  switch (name) {
    case "post_message":
      return sendMessageBody(input);
    case "define_subagent":
      return defineSubagentBody(input);
    case "swarm":
      return swarmBody(input);
    case "manage_task":
      return manageTaskBody(input);
    case "schedule":
      return scheduleBody(input);
    case "update_steps":
      return updateStepsBody(input);
    case "Skill":
      return skillBody(input);
    case "TaskUpdate":
      return taskUpdateBody(input);
    case "TaskStop": {
      const id = taskStopId(input);
      return id ? `Stops task \`${id}\`` : null;
    }
    case "TaskCreate":
      return taskCreateBody(input);
    case "TaskGet": {
      const id = str(input.taskId) ?? str(input.task_id);
      return id ? `Reads task \`#${id}\`` : null;
    }
    case "TaskList":
      return "Lists the session's tasks";
    case "TaskOutput":
      return taskOutputBody(input);
    default:
      return null;
  }
}

/** A result whose whole message fits one line: a launch, a receipt, an acknowledgement. Errors stay as they are. */
export function resultLine(name: string, result: ToolCallResult): string | null {
  if (result.is_error) return null;
  const text = result.text;
  if (isAgentTool(name)) {
    const id = asyncLaunchId(text);
    return id ? launchLine(id) : null;
  }
  if (isSendMessageTool(name)) return sendReceipt(text, name);
  if (isWorkflowTool(name)) return workflowLaunchLine(text);
  switch (name) {
    case "Skill":
      return skillLine(text);
    case "TaskStop":
      return taskStopLine(text);
    case "TaskUpdate":
    case "TaskList":
      return text.includes("\n") ? null : text.trim() || null;
    case "TaskCreate": {
      const id = createdTaskId(text);
      return id ? `created #${id}` : null;
    }
    case "TaskOutput": {
      const r = parseTaskOutput(text);
      return r && !r.output ? taskOutputLine(r) : null;
    }
    default:
      return null;
  }
}

/** A result kept as terminal text but rewritten to read: a TaskOutput record as its headline over the task's output. */
export function plainResult(name: string, result: ToolCallResult): string | null {
  if (result.is_error || name !== "TaskOutput") return null;
  const r = parseTaskOutput(result.text);
  return r?.output ? `${taskOutputLine(r)}\n\n${r.output}` : null;
}

/** A result that is a report written in markdown: a foreground agent's. */
export function proseResult(name: string, result: ToolCallResult): string | null {
  return isAgentTool(name) && !result.is_error && !resultLine(name, result) ? result.text : null;
}
