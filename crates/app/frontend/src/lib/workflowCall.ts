/** Display helpers for Workflow tool calls. Pure. */

const str = (v: unknown) => (typeof v === "string" && v !== "" ? v : null);

const longestTicks = (s: string) => Math.max(0, ...[...s.matchAll(/`+/g)].map((m) => m[0].length));

/** A fenced block whose fence outruns any backtick run inside, so a script holding ``` can't close it early. */
function fence(lang: string, text: string): string {
  const f = "`".repeat(Math.max(3, longestTicks(text) + 1));
  return `${f}${lang}\n${text}\n${f}`;
}

const code = (s: string) => {
  const f = "`".repeat(longestTicks(s) + 1);
  return f.length > 1 ? `${f} ${s} ${f}` : `${f}${s}${f}`;
};

/** A Workflow call as markdown: what it runs and resumes, its args as JSON, an inline script as JavaScript. Null when
 *  the input names nothing to run, so it falls back to JSON. */
export function workflowMarkdown(input: Record<string, unknown>): string | null {
  const script = str(input.script);
  const path = str(input.scriptPath);
  const saved = str(input.name);
  if (!script && !path && !saved) return null;
  const parts: string[] = [];
  if (path) parts.push(`Script ${code(path)}`);
  else if (saved) parts.push(`Saved workflow ${code(saved)}`);
  const resume = str(input.resumeFromRunId);
  if (resume) parts.push(`Resumes run ${code(resume)}`);
  if (input.args !== undefined) parts.push(fence("json", JSON.stringify(input.args, null, 2)));
  if (script) parts.push(fence("js", script));
  return parts.join("\n\n");
}

const LAUNCH = /^Workflow launched in background\.[\s\S]*?^Run ID: (\S+)/m;

/** The launch notice, whose rest is instructions to the model, as one line: its run id and summary. */
export function workflowLaunchLine(resultText: string): string | null {
  const id = LAUNCH.exec(resultText)?.[1];
  if (!id) return null;
  const summary = /^Summary: (.+)$/m.exec(resultText)?.[1];
  return `launched in background · run ${id}${summary ? ` · ${summary}` : ""}`;
}
