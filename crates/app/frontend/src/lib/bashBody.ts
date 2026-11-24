/** One rendered line of a shell tool call: a `#` note, or a line of the script. */
export interface BashLine {
  kind: "note" | "cmd";
  text: string;
}

/** 300000 → "5m", 30000 → "30s" — the raw millisecond count says little at a
 *  glance, and these are always round numbers in practice. */
function humanMs(ms: number): string {
  if (ms % 60000 === 0) return `${ms / 60000}m`;
  if (ms % 1000 === 0) return `${ms / 1000}s`;
  return `${ms}ms`;
}

/** A shell command, as either CLI names the tool. */
export const isBashTool = (name: string) => name === "Bash" || name === "run_command";

/**
 * A shell call as a shell snippet: its description and settings as `#` comments,
 * then the script itself, one line per line.
 *
 * Half of all Bash calls in a working corpus are multi-line, and as JSON every
 * one of those newlines arrives as a literal `\n` inside one long string —
 * which is why a heredoc or a loop reads as a wall of escapes.
 *
 * Returns null when there's no string command, so anything unexpected falls
 * back to the JSON view.
 */
export function bashLines(input: Record<string, unknown>): BashLine[] | null {
  const command = input.command ?? input.CommandLine;
  if (typeof command !== "string" || command === "") return null;

  const notes: BashLine[] = [];
  const note = (text: string) => notes.push({ kind: "note", text: `# ${text}` });
  const description = input.description ?? input.toolSummary;
  if (typeof description === "string" && description) note(description);
  if (typeof input.Cwd === "string" && input.Cwd) note(`in ${input.Cwd}`);
  if (input.run_in_background === true) note("runs in the background");
  if (input.IsDaemon === true) note("keeps running as a daemon");
  if (input.BypassSandbox === true) note("runs outside the sandbox");
  if (typeof input.timeout === "number" && input.timeout > 0) note(`timeout ${humanMs(input.timeout)}`);
  const notify = input.NotificationTimeoutSeconds;
  if (typeof notify === "number" && notify > 0) note(`notifies after ${humanMs(notify * 1000)}`);
  return [...notes, ...command.split("\n").map((text): BashLine => ({ kind: "cmd", text }))];
}

/** The lines as text — what the transcript renders AND what the find bar
 *  matches, so offsets agree. */
export function bashText(lines: BashLine[]): string {
  return lines.map((l) => l.text).join("\n");
}
