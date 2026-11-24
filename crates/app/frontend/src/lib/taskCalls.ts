/** Display helpers for Skill and the task tools (TaskCreate, TaskUpdate, TaskGet, TaskList, TaskOutput, TaskStop), and
 *  for Antigravity's manage_task, schedule and update_steps. Pure. */

const str = (v: unknown) => (typeof v === "string" && v !== "" ? v : null);
export const taskIds = (v: unknown) => (Array.isArray(v) && v.length ? v.map((x) => `#${String(x)}`).join(", ") : null);

/** A Skill call: the skill, then its arguments as the markdown they usually are. */
export function skillBody(input: Record<string, unknown>): string | null {
  const skill = str(input.skill) ?? str(input.command);
  if (!skill) return null;
  const args = str(input.args);
  return args ? `Runs skill \`${skill}\`\n\n${args}` : `Runs skill \`${skill}\``;
}

/** A TaskCreate call: the subject it names the task, its spinner text, then its description. */
export function taskCreateBody(input: Record<string, unknown>): string | null {
  const subject = str(input.subject);
  if (!subject) return null;
  const lines = [`Creates task **${subject}**`];
  const active = str(input.activeForm);
  if (active) lines.push(`*${active}*`);
  const description = str(input.description);
  if (description) lines.push(description);
  return lines.join("\n\n");
}

/** A Skill result as one line: Claude Code's launch notice says only that the skill started. */
export function skillLine(resultText: string): string | null {
  if (/^Launching skill: /.test(resultText)) return "launched";
  const forked = /^Skill "[^"]+" launched \(forked execution/.test(resultText);
  return forked ? "launched in the background" : null;
}

/** What a TaskUpdate changes, as markdown; its description, the part worth reading, last. */
export function taskUpdateBody(input: Record<string, unknown>): string | null {
  const id = str(input.taskId) ?? (typeof input.taskId === "number" ? String(input.taskId) : null);
  if (!id) return null;
  const lines: string[] = [`Updates task #${id}`];
  const status = str(input.status);
  if (status) lines.push(`**Status** \`${status}\``);
  const subject = str(input.subject);
  if (subject) lines.push(`**Subject** ${subject}`);
  const blockedBy = taskIds(input.addBlockedBy);
  if (blockedBy) lines.push(`**Blocked by** ${blockedBy}`);
  const blocks = taskIds(input.addBlocks);
  if (blocks) lines.push(`**Blocks** ${blocks}`);
  const description = str(input.description);
  if (description) lines.push(description);
  return lines.join("\n\n");
}

/** A TaskUpdate's or TaskGet's row: the task by number and, where the session created it, its subject. */
export function taskHeader(input: Record<string, unknown>, subjects: Map<string, string>): string | null {
  const raw = input.taskId ?? input.task_id;
  const id = str(raw) ?? (typeof raw === "number" ? String(raw) : null);
  if (!id) return null;
  const subject = subjects.get(id);
  return subject ? `#${id} ${subject}` : `#${id}`;
}

export const taskStopId = (input: Record<string, unknown>) => str(input.task_id) ?? str(input.taskId);

/** A TaskStop receipt (`{"message":"Successfully stopped task: … (command)"}`) as one line. */
export function taskStopLine(resultText: string): string | null {
  try {
    const r = JSON.parse(resultText);
    if (typeof r?.message !== "string") return null;
    return /^Successfully stopped task/.test(r.message) ? "stopped" : r.message;
  } catch {
    return null;
  }
}

/** A TaskCreate's number, from its result (`Task #3 created successfully: …`). */
export const createdTaskId = (resultText: string | null) =>
  resultText ? (/^Task #(\d+) created successfully/.exec(resultText)?.[1] ?? null) : null;

export interface TaskOutputRecord {
  retrieval: string | null;
  taskId: string | null;
  type: string | null;
  status: string | null;
  exitCode: string | null;
  output: string | null;
}

/** TaskOutput's `<retrieval_status>…</retrieval_status>` record, or null when the result isn't one. */
export function parseTaskOutput(resultText: string): TaskOutputRecord | null {
  if (!resultText.startsWith("<retrieval_status>")) return null;
  const tag = (t: string) => new RegExp(`<${t}>([\\s\\S]*?)</${t}>`).exec(resultText)?.[1]?.trim() ?? null;
  const output = /<output>\n?([\s\S]*?)\n?<\/output>/.exec(resultText)?.[1] ?? null;
  return {
    retrieval: tag("retrieval_status"),
    taskId: tag("task_id"),
    type: tag("task_type"),
    status: tag("status"),
    exitCode: tag("exit_code"),
    output: output || null,
  };
}

const TASK_TYPES: Record<string, string> = { local_bash: "shell command", local_agent: "agent", mcp_task: "MCP task" };
const RETRIEVAL: Record<string, string> = { timeout: "stopped waiting", not_ready: "not ready yet" };

/** A TaskOutput record's headline: what the task is, where it stands, and whether the wait gave up. */
export function taskOutputLine(r: TaskOutputRecord): string {
  const parts = [r.type ? (TASK_TYPES[r.type] ?? r.type) : null, r.status?.replace(/_/g, " ") ?? null];
  if (r.exitCode) parts.push(`exit ${r.exitCode}`);
  if (r.retrieval && RETRIEVAL[r.retrieval]) parts.push(RETRIEVAL[r.retrieval]);
  return parts.filter(Boolean).join(" · ");
}

/** What a TaskOutput call asked for: how long it would wait on which task. */
export function taskOutputBody(input: Record<string, unknown>): string | null {
  const id = taskStopId(input);
  if (!id) return null;
  if (input.block === false) return `Reads task \`${id}\` without waiting`;
  const ms = typeof input.timeout === "number" ? input.timeout : null;
  const wait = ms === null ? "" : ms % 60000 === 0 ? ` up to ${ms / 60000}m` : ` up to ${Math.round(ms / 1000)}s`;
  return `Waits${wait} for task \`${id}\``;
}

const text = (v: unknown) => str(v) ?? (typeof v === "number" ? String(v) : null);

/** A manage_task call as what it does to which background task. */
export function manageTaskBody(input: Record<string, unknown>): string | null {
  const action = str(input.Action);
  if (!action) return null;
  const id = str(input.TaskId);
  const on = id ? ` \`${id}\`` : "";
  switch (action) {
    case "list":
      return "Lists the background tasks";
    case "kill":
      return `Stops task${on}`;
    case "status":
      return `Reads task${on}`;
    case "send_input": {
      const sent = str(input.Input);
      return sent ? `Sends input to task${on}\n\n\`\`\`\n${sent}\n\`\`\`` : `Sends input to task${on}`;
    }
    default:
      return `Runs \`${action}\` on task${on}`;
  }
}

/** When a schedule call fires: a one-shot timer, or a cron expression. */
function scheduleWhen(input: Record<string, unknown>): string | null {
  const cron = str(input.CronExpression);
  if (cron) return `on cron \`${cron}\``;
  const secs = typeof input.DurationSeconds === "number" ? input.DurationSeconds : null;
  if (secs === null) return null;
  return secs % 60 === 0 && secs > 0 ? `in ${secs / 60}m` : `in ${secs}s`;
}

/** A schedule call: when it fires, how often, then the prompt it delivers. */
export function scheduleBody(input: Record<string, unknown>): string | null {
  const when = scheduleWhen(input);
  const prompt = str(input.Prompt);
  if (!when && !prompt) return null;
  const lines = [when ? `Fires ${when}` : "Fires on a schedule"];
  const max = text(input.MaxIterations);
  if (max) lines[0] += `, at most ${max} times`;
  if (input.IsDaemon === true) lines[0] += ", after this task too";
  const until = str(input.TimerCondition);
  if (until && until !== "never") lines.push(`**Cancelled by** ${until === "any" ? "any message" : `a message from \`${until}\``}`);
  if (prompt) lines.push(prompt);
  return lines.join("\n\n");
}

interface Step {
  title: string;
  status: string;
}

function stepsOf(input: Record<string, unknown>): Step[] {
  const list = input.steps;
  if (!Array.isArray(list)) return [];
  return list
    .map((s): Step => ({ title: str((s as Step)?.title) ?? "", status: str((s as Step)?.status) ?? "pending" }))
    .filter((s) => s.title !== "");
}

const STEP_MARKS: Record<string, string> = { done: "✓", in_progress: "▸", pending: "○", skipped: "–", failed: "✗" };

/** An update_steps call as the checklist it replaces the plan with; the step under way in bold. */
export function updateStepsBody(input: Record<string, unknown>): string | null {
  const steps = stepsOf(input);
  if (steps.length === 0) return null;
  return steps
    .map((s) => {
      const title = s.status === "in_progress" ? `**${s.title}**` : s.title;
      const note = s.status === "skipped" || s.status === "failed" ? ` *(${s.status})*` : "";
      return `- ${STEP_MARKS[s.status] ?? "○"} ${title}${note}`;
    })
    .join("\n");
}

export interface TaskRow {
  /** Replaces the row's input summary; null keeps it. */
  header: string | null;
  status: string | null;
  chips: string[];
}

/** How a task tool's row reads: the task named by subject or by what it runs, with its status and id. */
export function taskRow(
  name: string,
  input: Record<string, unknown>,
  resultText: string | null,
  names: { background: Map<string, string>; tasks: Map<string, string> },
): TaskRow | null {
  switch (name) {
    case "TaskUpdate": {
      const blockedBy = taskIds(input.addBlockedBy);
      return {
        header: taskHeader(input, names.tasks),
        status: str(input.status),
        chips: blockedBy ? [`blocked by ${blockedBy}`] : [],
      };
    }
    case "TaskGet":
      return { header: taskHeader(input, names.tasks), status: null, chips: [] };
    case "TaskCreate": {
      const id = createdTaskId(resultText);
      return { header: null, status: null, chips: id ? [`#${id}`] : [] };
    }
    case "TaskStop":
    case "TaskOutput": {
      const id = taskStopId(input);
      const named = id ? names.background.get(id) : undefined;
      const record = name === "TaskOutput" && resultText ? parseTaskOutput(resultText) : null;
      return { header: named ?? null, status: record?.status ?? null, chips: named && id ? [id] : [] };
    }
    case "manage_task": {
      const id = str(input.TaskId);
      const named = id ? names.background.get(id) : undefined;
      return { header: named ?? null, status: null, chips: named && id ? [id] : [] };
    }
    case "update_steps": {
      const steps = stepsOf(input);
      if (steps.length === 0) return null;
      const current = steps.find((s) => s.status === "in_progress");
      const done = steps.filter((s) => s.status === "done").length;
      return { header: current?.title ?? null, status: null, chips: [`${done}/${steps.length} done`] };
    }
    default:
      return null;
  }
}
