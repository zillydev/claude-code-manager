// A tool call's one-line summary, the port of `display::tool_input_summary` (crates/core/src/session/display.rs) for a
// call whose input is still streaming. Both are held to crates/core/src/session/testdata/tool-summaries.json.

type Input = Record<string, unknown>;

const MAX = 120;

const oneLine = (s: string) => s.replace(/[\n\r]/g, " ");

/** At most `max` characters, a cut end marked with `…`. Counted in code points, as Rust counts chars. */
function truncate(s: string, max: number): string {
  const chars = Array.from(oneLine(s));
  return chars.length <= max ? chars.join("") : `${chars.slice(0, max - 1).join("")}…`;
}

/** A path's end names the file; its start is the part a reader can spare. */
function truncateFront(s: string, max: number): string {
  const chars = Array.from(oneLine(s));
  return chars.length <= max ? chars.join("") : `…${chars.slice(chars.length - (max - 1)).join("")}`;
}

const json = (v: unknown) => JSON.stringify(v) ?? "null";

/** The first entry of a list-shaped input: what a reader would recognise the call by. */
function firstOf(input: Input, list: string, field: string): string | null {
  const items = input[list];
  if (!Array.isArray(items) || items.length === 0) return null;
  const first = items[0] as Input | null;
  const v = first && typeof first === "object" ? first[field] : undefined;
  return typeof v === "string" ? v : null;
}

/** The prefix of `s` that is at most `bytes` long in UTF-8, cut at a character's edge (`str::floor_char_boundary`). */
function floorBytes(s: string, bytes: number): string {
  let n = 0;
  let out = "";
  for (const c of s) {
    const size = c.codePointAt(0)! < 0x80 ? 1 : c.codePointAt(0)! < 0x800 ? 2 : c.codePointAt(0)! < 0x10000 ? 3 : 4;
    if (n + size > bytes) break;
    n += size;
    out += c;
  }
  return out;
}

/** The first `key: '…'` string literal in a `meta` object (any of the three JS quotes; escapes kept as written). */
function metaString(meta: string, key: string): string | null {
  const found = meta.indexOf(`${key}:`);
  if (found < 0) return null;
  const rest = meta.slice(found + key.length + 1).trimStart();
  const quote = rest[0];
  if (quote !== "'" && quote !== '"' && quote !== "`") return null;
  let escaped = false;
  for (let i = 1; i < rest.length; i++) {
    const c = rest[i];
    if (c === "\\" && !escaped) escaped = true;
    else if (c === quote && !escaped) return rest.slice(1, i);
    else escaped = false;
  }
  return null;
}

function workflowLabel(input: Input): string | null {
  const field = (k: string) => (typeof input[k] === "string" && input[k] !== "" ? (input[k] as string) : null);
  const description = field("Description");
  if (description) return description;
  const scriptPath = field("ScriptPath");
  if (scriptPath) {
    const file = scriptPath.split("/").pop() ?? scriptPath;
    const dot = file.lastIndexOf(".");
    return dot < 0 ? file : file.slice(0, dot);
  }
  const script = field("Script");
  if (script) return script.split("\n").map((l) => l.trim()).find((l) => l !== "") ?? null;
  const inline = field("script");
  if (inline) {
    const at = inline.indexOf("meta");
    if (at < 0) return null;
    const meta = floorBytes(inline.slice(at), 4000);
    const name = metaString(meta, "name");
    const desc = metaString(meta, "description");
    return name && desc ? `${name} · ${desc}` : (name ?? desc);
  }
  const path = field("scriptPath");
  if (path) {
    const file = path.split("/").pop() ?? path;
    return file.endsWith(".js") ? file.slice(0, -3) : file;
  }
  return field("name");
}

/** A call that acts on a named thing, by that name: the skill it runs, or the task it changes, reads or stops. */
function namedLabel(name: string, input: Input): string | null {
  const text = (v: unknown) => (typeof v === "string" ? v : json(v));
  const field = (k: string) => (k in input && input[k] !== undefined ? text(input[k]) : null) || null;
  switch (name) {
    case "Skill": {
      const skill = field("skill") ?? field("command");
      if (!skill) return null;
      const args = field("args");
      return args ? `${skill} · ${args}` : skill;
    }
    case "TaskUpdate": {
      const id = field("taskId");
      if (!id) return null;
      const changes = Object.entries(input)
        .filter(([k]) => k !== "taskId")
        .map(([k, v]) => (Array.isArray(v) ? `${k} ${v.map(text).join(", ")}` : `${k} ${text(v)}`));
      return `#${id} ${changes.join(" · ")}`.trimEnd();
    }
    case "TaskCreate":
      return field("subject");
    case "TaskList":
      return "all tasks";
    case "TaskStop":
    case "TaskGet":
    case "TaskOutput":
      return field("task_id") ?? field("taskId");
    case "manage_task": {
      const action = field("Action");
      if (!action) return null;
      const id = field("TaskId");
      return id ? `${action} · ${id}` : action;
    }
    case "schedule": {
      const cron = field("CronExpression");
      const secs = field("DurationSeconds");
      const when = cron ? `cron ${cron}` : secs ? `in ${secs}s` : null;
      const prompt = field("Prompt");
      return when && prompt ? `${when} · ${prompt}` : (when ?? prompt);
    }
    case "swarm":
      return field("Description") ?? field("Prompt");
    case "find_by_name": {
      const pattern = field("Pattern");
      if (!pattern) return null;
      const dir = field("SearchDirectory");
      return dir ? `${pattern} in ${dir}` : pattern;
    }
    case "read_resource": {
      const server = field("ServerName");
      const uri = field("Uri");
      return server && uri ? `${server} · ${uri}` : (uri ?? server);
    }
    case "list_resources":
      return field("ServerName");
    default:
      return null;
  }
}

const KEYS: Record<string, string[]> = {
  Bash: ["command", "description"],
  Read: ["file_path"],
  Write: ["file_path"],
  Edit: ["file_path"],
  MultiEdit: ["file_path"],
  NotebookEdit: ["notebook_path"],
  Grep: ["pattern"],
  Glob: ["pattern"],
  WebFetch: ["url"],
  WebSearch: ["query"],
  Agent: ["description", "prompt"],
  Task: ["description", "prompt"],
  SendMessage: ["summary", "message", "content"],
  run_command: ["CommandLine", "toolSummary"],
  edit_file: ["Path"],
  write_file: ["Path"],
  read_file: ["Path"],
  view_file: ["AbsolutePath", "Path"],
  replace_file_content: ["TargetFile"],
  multi_replace_file_content: ["TargetFile"],
  write_to_file: ["TargetFile"],
  list_dir: ["DirectoryPath"],
  grep_search: ["Query", "Pattern"],
  search_web: ["query", "Query"],
  read_url_content: ["Url"],
  invoke_subagent: ["Description", "Role", "Prompt"],
  define_subagent: ["name", "description"],
  send_message: ["Summary", "Message", "Content"],
  post_message: ["Summary", "Message", "Content"],
};
const ANY_KEYS = [
  "query", "file_path", "path", "command", "description", "prompt", "Query", "Path", "TargetFile",
  "AbsolutePath", "DirectoryPath", "CommandLine", "Description", "Prompt",
];
const PATH_KEYS = new Set(["file_path", "notebook_path", "path", "Path", "TargetFile", "AbsolutePath", "DirectoryPath"]);

/** The summary a tool card's header shows for `input`. */
export function toolSummary(name: string, input: Input): string {
  const listed =
    name === "AskUserQuestion" || name === "ask_question"
      ? firstOf(input, "questions", "question")
      : name === "TodoWrite"
        ? firstOf(input, "todos", "content")
        : name === "update_steps"
          ? firstOf(input, "steps", "title")
          : name === "invoke_subagent"
            ? (firstOf(input, "Subagents", "Role") ?? firstOf(input, "Subagents", "Prompt"))
            : null;
  if (listed !== null) return truncate(listed, MAX);
  if (name === "Workflow" || name === "run_workflow") {
    const label = workflowLabel(input);
    if (label !== null) return truncate(label, MAX);
  }
  const named = namedLabel(name, input);
  if (named !== null) return truncate(named, MAX);
  for (const k of KEYS[name] ?? ANY_KEYS) {
    if (!(k in input)) continue;
    const v = input[k];
    if (typeof v === "string") return PATH_KEYS.has(k) ? truncateFront(v, MAX) : truncate(v, MAX);
  }
  return truncate(json(input), MAX);
}
