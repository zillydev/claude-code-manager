import type { InfoReply } from "./control";

// The `/` menu's pure parts and the composer's verdict on a text about to be sent.

export type Source = "project" | "synced" | null;
export interface CommandRow { name: string; description: string; argumentHint: string; aliases: string[]; builtin: boolean; source: Source }
/** `own`: the session's folder's own list (`folderFrom` null), so a name missing from it is unlisted. */
export interface CommandList { rows: CommandRow[]; own: boolean }

export interface Ranked { row: CommandRow; tier: 0 | 1 | 2 | 3 | 4 | 5; alias: string | null }

export type Action = "terminal" | "send-anyway";
export type Verdict = { kind: "send" } | { kind: "refuse"; text: string; actions: Action[] };

/** The TUI's own commands, each answering `unavailable_headless` (recorded in `slash-terminal-only` and `local-commands`), and
 *  `mcp`, which runs headless only to point at the terminal. A piece that builds a command's form takes its name out. */
export const TERMINAL_ONLY: ReadonlySet<string> = new Set([
  "access", "add-dir", "artifacts", "autofix-pr", "background", "branch", "brief", "btw", "bug", "cd", "chrome", "cloud-plugins",
  "copy", "design-login", "desktop", "diff", "exit", "export", "fork", "help", "hooks", "ide", "keybindings", "login", "memory",
  "mobile", "passes", "permissions", "plan", "plugin", "powerup", "privacy-settings", "pro-trial-expired", "project", "quit",
  "rate-limit-options", "release-notes", "remote-control", "remote-env", "resume", "rewind", "scroll-speed", "session",
  "setup-bedrock", "setup-vertex", "skills", "status", "statusline", "subtask", "tasks", "teleport", "terminal-setup", "theme",
  "tui", "ultraplan", "use-case", "vim", "web-setup", "wellbeing", "workflows",
  "mcp",
]);

const CLEAR = new Set(["clear", "reset", "new"]);

const SUFFIXES: [string, Exclude<Source, null>][] = [[" (project)", "project"], [" (claude.ai sync)", "synced"]];

export function list(reply: InfoReply | null): CommandList | null {
  if (!reply) return null;
  const own = reply.folderFrom === null;
  const rows = reply.info.folder.commands.map((c): CommandRow => {
    const suffix = SUFFIXES.find(([s]) => c.description.endsWith(s));
    return {
      name: c.name,
      description: suffix ? c.description.slice(0, -suffix[0].length) : c.description,
      argumentHint: c.argumentHint,
      aliases: c.aliases,
      builtin: c.builtin,
      source: suffix?.[1] ?? null,
    };
  });
  // Another folder's project, user and plugin skills are not this folder's.
  return { rows: own ? rows : rows.filter((r) => r.builtin || r.source === "synced"), own };
}

/** The refusal a command name gets whatever the list says, or null. */
function byName(name: string): Verdict | null {
  if (CLEAR.has(name)) return { kind: "refuse", text: "/clear isn't available here: use + Claude to start a new session.", actions: [] };
  if (TERMINAL_ONLY.has(name)) return { kind: "refuse", text: `/${name} works only in the Terminal tab.`, actions: ["terminal"] };
  // `model`'s: headless answers that the Agent SDK has no fast mode.
  if (name === "fast") return { kind: "refuse", text: "Fast mode works only in the Terminal tab.", actions: ["terminal"] };
  return null;
}

export function menuRows(list: CommandList): CommandRow[] {
  return list.rows.filter((r) => !r.name.startsWith("__") && byName(r.name) === null);
}

/** The end of the first word: the first whitespace, or the text's end. */
function wordEnd(text: string): number {
  const i = text.search(/\s/);
  return i < 0 ? text.length : i;
}

/** "/name" when the text starts with a slash and a name holding no other slash. */
export function firstWord(text: string): string | null {
  const word = text.slice(0, wordEnd(text));
  return /^\/[^/]+$/.test(word) ? word : null;
}

/** The menu's query, the first word without its slash, while the caret is in that word; null otherwise. */
export function menuQuery(text: string, caret: number): string | null {
  if (!text.startsWith("/")) return null;
  const end = wordEnd(text);
  if (caret < 1 || caret > end) return null;
  const word = text.slice(1, end);
  return word.includes("/") ? null : word;
}

type Test = (s: string, q: string) => boolean;
const equal: Test = (s, q) => s === q;
const starts: Test = (s, q) => s.startsWith(q);
const holds: Test = (s, q) => s.includes(q);
const TIERS: [Ranked["tier"], "name" | "alias", Test][] = [
  [0, "name", equal], [0, "alias", equal], [1, "name", starts], [2, "alias", starts], [3, "name", holds], [4, "alias", holds],
];

function rankOne(row: CommandRow, q: string): Ranked | null {
  if (q === "") return { row, tier: 0, alias: null };
  for (const [tier, on, test] of TIERS) {
    if (on === "name") {
      if (test(row.name.toLowerCase(), q)) return { row, tier, alias: null };
      continue;
    }
    const alias = row.aliases.find((a) => test(a.toLowerCase(), q));
    if (alias !== undefined) return { row, tier, alias };
  }
  return row.description.toLowerCase().includes(q) ? { row, tier: 5, alias: null } : null;
}

export function rank(rows: CommandRow[], query: string): Ranked[] {
  const q = query.toLowerCase();
  return rows
    .map((row) => rankOne(row, q))
    .filter((r): r is Ranked => r !== null)
    .sort((a, b) => a.tier - b.tier || (a.row.name < b.row.name ? -1 : a.row.name > b.row.name ? 1 : 0));
}

/** The row highlighted before the user moves it: only one the query starts, and never for a name refused by name, so a
 *  command typed whole and Enter does what it names. */
export function firstHighlight(ranked: Ranked[], query: string): string | null {
  const first = ranked[0];
  if (!first || first.tier > 2 || byName(query.toLowerCase())) return null;
  return first.row.name;
}

/** The text with its first word replaced by "/name"; the rest, newlines and all, kept. */
export function withCommand(text: string, name: string): string {
  return `/${name}${text.slice(wordEnd(text))}`;
}

/** A listed command's argument hint while the text is exactly "/name " with the caret at its end. */
export function ghost(text: string, caret: number, rows: CommandRow[]): string | null {
  const name = /^\/([^\s/]+) $/.exec(text)?.[1];
  if (name === undefined || caret !== text.length) return null;
  return rows.find((r) => r.name === name)?.argumentHint || null;
}

/** Whether `text` runs a command `list` holds, by name or alias: the file keeps it as a command turn, not a prompt. */
export function listed(text: string, list: CommandList | null): boolean {
  const name = firstWord(text.trimStart())?.slice(1);
  return name !== undefined && !!list?.rows.some((r) => r.name === name || r.aliases.includes(name));
}

export function verdict(text: string, list: CommandList | null): Verdict {
  const t = text.trimStart();
  if (t.startsWith("!")) return { kind: "refuse", text: "Shell commands run only in the terminal: use the Terminal tab.", actions: ["terminal"] };
  const word = firstWord(t);
  if (word === null) return { kind: "send" };
  const name = word.slice(1);
  const refused = byName(name);
  if (refused) return refused;
  // Only the folder's own list can say a name is missing: another folder's lacks this one's skills.
  if (list?.own && !list.rows.some((r) => r.name === name || r.aliases.includes(name))) {
    return { kind: "refuse", text: `Claude doesn't list /${name} here. It may work in the Terminal tab.`, actions: ["send-anyway", "terminal"] };
  }
  return { kind: "send" };
}
