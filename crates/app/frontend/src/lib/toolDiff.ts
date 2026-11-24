/** One rendered line of a tool's body. `ctx` is unchanged context.
 *
 *  `side`/`index` say where the line came from, so the renderer can borrow the
 *  syntax tokens of that side — highlighting each side as a whole keeps
 *  multi-line strings and comments intact, which per-line highlighting can't. */
export interface DiffLine {
  kind: "ctx" | "add" | "del";
  text: string;
  side?: "old" | "new";
  index?: number;
}

/** Past this many lines the O(n·m) table isn't worth it — such an "edit" is a
 *  wholesale replacement anyway, so show it as one deletion and one addition. */
const LCS_LINE_LIMIT = 1500;

/** Line-level diff via LCS. Pure, so the renderer and the find matcher can
 *  derive the SAME text from it (see `diffText`). */
export function diffLines(oldText: string, newText: string): DiffLine[] {
  const a = oldText.split("\n");
  const b = newText.split("\n");

  if (a.length * b.length > LCS_LINE_LIMIT * LCS_LINE_LIMIT) {
    return [
      ...a.map((text, index): DiffLine => ({ kind: "del", text, side: "old", index })),
      ...b.map((text, index): DiffLine => ({ kind: "add", text, side: "new", index })),
    ];
  }

  // lcs[i][j] = length of the longest common subsequence of a[i..] and b[j..].
  const lcs: number[][] = Array.from({ length: a.length + 1 }, () =>
    new Array<number>(b.length + 1).fill(0),
  );
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      lcs[i][j] = a[i] === b[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
    }
  }

  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      out.push({ kind: "ctx", text: a[i], side: "new", index: j });
      i++;
      j++;
    } else if (lcs[i + 1][j] >= lcs[i][j + 1]) {
      out.push({ kind: "del", text: a[i], side: "old", index: i });
      i++;
    } else {
      out.push({ kind: "add", text: b[j], side: "new", index: j });
      j++;
    }
  }
  while (i < a.length) {
    out.push({ kind: "del", text: a[i], side: "old", index: i });
    i++;
  }
  while (j < b.length) {
    out.push({ kind: "add", text: b[j], side: "new", index: j });
    j++;
  }
  return out;
}

const str = (v: unknown): string | null => (typeof v === "string" ? v : null);

/** What a file-editing call changes, whichever CLI's tool made it: one replacement, a whole file, or several hunks. */
type FileEdit =
  | { kind: "replace"; old: string; new: string; path: string | null }
  | { kind: "write"; content: string; path: string | null }
  | { kind: "multi"; edits: { old: string; new: string }[] };

/** Each `[old, new]` pair of a list of hunks, or null when any is malformed. */
function hunks(list: unknown, oldKey: string, newKey: string): { old: string; new: string }[] | null {
  if (!Array.isArray(list) || list.length === 0) return null;
  const out: { old: string; new: string }[] = [];
  for (const e of list) {
    const o = str((e as Record<string, unknown>)?.[oldKey]);
    const n = str((e as Record<string, unknown>)?.[newKey]);
    if (o === null || n === null) return null;
    out.push({ old: o, new: n });
  }
  return out;
}

function fileEdit(name: string, input: Record<string, unknown>): FileEdit | null {
  const replace = (o: unknown, n: unknown, path: unknown): FileEdit | null => {
    const oldS = str(o);
    const newS = str(n);
    return oldS === null || newS === null ? null : { kind: "replace", old: oldS, new: newS, path: str(path) };
  };
  const write = (content: unknown, path: unknown): FileEdit | null => {
    const c = str(content);
    return c === null ? null : { kind: "write", content: c, path: str(path) };
  };
  const multi = (edits: { old: string; new: string }[] | null): FileEdit | null =>
    edits ? { kind: "multi", edits } : null;
  switch (name) {
    case "Edit":
    case "Update":
      return replace(input.old_string, input.new_string, input.file_path);
    case "Write":
      return write(input.content, input.file_path);
    case "NotebookEdit":
      return replace(input.old_source ?? "", input.new_source, input.notebook_path);
    case "MultiEdit":
      return multi(hunks(input.edits, "old_string", "new_string"));
    case "edit_file":
      return replace(input.Target, input.Replacement, input.Path);
    case "replace_file_content":
      return replace(input.TargetContent, input.ReplacementContent, input.TargetFile);
    case "write_file":
      return write(input.Content, input.Path);
    case "write_to_file":
      return write(input.CodeContent, input.TargetFile);
    case "multi_replace_file_content":
      return multi(hunks(input.ReplacementChunks, "TargetContent", "ReplacementContent"));
    default:
      return null;
  }
}

/**
 * The diff view for a tool call, or `null` when the tool isn't one of the
 * file-editing kinds (or its input isn't the shape we expect — a malformed
 * call must fall back to the JSON view rather than render nothing).
 *
 * Both CLIs show these as +/- diffs in the terminal; as pretty-printed JSON
 * with `\n`-escaped strings they are unreadable, for exactly the tools used most.
 */
export function toolDiff(name: string, input: Record<string, unknown>): DiffLine[] | null {
  const edit = fileEdit(name, input);
  if (!edit) return null;
  switch (edit.kind) {
    case "replace":
      return diffLines(edit.old, edit.new);
    case "write":
      // A new file is all additions — there is no "before" to diff against.
      return edit.content.split("\n").map((text, index): DiffLine => ({ kind: "add", text, side: "new", index }));
    case "multi": {
      const out: DiffLine[] = [];
      for (const [n, e] of edit.edits.entries()) {
        if (n > 0) out.push({ kind: "ctx", text: "" }); // blank line between hunks
        out.push(...diffLines(e.old, e.new));
      }
      return out;
    }
  }
}

/** One line as text, `git diff`-style. The renderer emits exactly this per
 *  line (plus a newline), so a line's prefix can never drift between what is
 *  displayed and what is searched. */
export function diffLineText(line: DiffLine): string {
  const mark = line.kind === "add" ? "+" : line.kind === "del" ? "-" : " ";
  return `${mark} ${line.text}`;
}

/** The whole diff as text. This is what the transcript renders AND what the
 *  find bar matches against — one derivation, so a match inside a collapsed
 *  edit paints at the right offsets once it expands. */
export function diffText(lines: DiffLine[]): string {
  return lines.map(diffLineText).join("\n");
}

/** The two texts a tool's diff was computed from, so the renderer can
 *  highlight each side once and index into the result. `null` for tools with
 *  no diff view, and for a multi-hunk edit — its hunks come from many texts, so
 *  its lines carry no usable `index` and render unhighlighted. */
export function diffSources(
  name: string,
  input: Record<string, unknown>,
): { old: string; new: string; path: string | null } | null {
  const edit = fileEdit(name, input);
  if (!edit || edit.kind === "multi") return null;
  return edit.kind === "write"
    ? { old: "", new: edit.content, path: edit.path }
    : { old: edit.old, new: edit.new, path: edit.path };
}
