/** A task notification's report as markdown. Pure. */

const TRUNCATED = /\n\.\.\. \(truncated (\d+) chars, full result in (.+)\)\s*$/;

type Json = string | number | boolean | null | Json[] | { [k: string]: Json };

// Thrown when a scalar is cut off by the end of the text; the containers around it keep what they have.
const CUT_SCALAR = new Error("cut scalar");

/** JSON read as far as it goes: a value Claude Code cut off mid-string or mid-object keeps what arrived. Throws on
 *  anything that isn't the start of JSON. */
export function parsePartialJson(text: string): Json {
  let i = 0;
  const ws = () => {
    while (i < text.length && /\s/.test(text[i])) i++;
  };
  const str = (): string => {
    i++;
    let out = "";
    while (i < text.length) {
      const c = text[i++];
      if (c === '"') return out;
      if (c !== "\\") {
        out += c;
        continue;
      }
      if (i >= text.length) break;
      const e = text[i++];
      if (e === "u") {
        const hex = text.slice(i, i + 4);
        if (!/^[0-9a-fA-F]{4}$/.test(hex)) break;
        out += String.fromCharCode(parseInt(hex, 16));
        i += 4;
      } else {
        out += { n: "\n", t: "\t", r: "\r", b: "\b", f: "\f" }[e] ?? e;
      }
    }
    return out;
  };
  const value = (): Json => {
    ws();
    const c = text[i];
    if (c === '"') return str();
    if (c === "{") {
      i++;
      const obj: { [k: string]: Json } = {};
      for (;;) {
        ws();
        if (i >= text.length || text[i] === "}") return i++, obj;
        if (text[i] !== '"') throw new Error("key");
        const key = str();
        ws();
        if (i >= text.length) return obj;
        if (text[i++] !== ":") throw new Error("colon");
        ws();
        if (i >= text.length) return obj;
        try {
          obj[key] = value();
        } catch (e) {
          if (e === CUT_SCALAR) return obj;
          throw e;
        }
        ws();
        if (text[i] === ",") i++;
      }
    }
    if (c === "[") {
      i++;
      const arr: Json[] = [];
      for (;;) {
        ws();
        if (i >= text.length || text[i] === "]") return i++, arr;
        try {
          arr.push(value());
        } catch (e) {
          if (e === CUT_SCALAR) return arr;
          throw e;
        }
        ws();
        if (text[i] === ",") i++;
      }
    }
    const lit = /^(?:true|false|null|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)/.exec(text.slice(i));
    if (!lit) {
      const rest = text.slice(i);
      const cut = ["true", "false", "null"].some((w) => w.startsWith(rest)) || /^-?\d*\.?\d*[eE]?[+-]?$/.test(rest);
      throw cut ? CUT_SCALAR : new Error("value");
    }
    i += lit[0].length;
    return JSON.parse(lit[0]) as Json;
  };
  return value();
}

const isScalar = (v: Json) => v === null || typeof v !== "object";

/** A value as markdown: strings as the markdown they hold, each field under a bold label naming its path. */
function render(v: Json, label: string | null): string[] {
  const head = label ? `**${label}**` : null;
  if (typeof v === "string") return [head ? `${head}\n\n${v}` : v];
  if (isScalar(v)) return [head ? `${head}: ${String(v)}` : String(v)];
  if (Array.isArray(v)) {
    if (v.every((x) => isScalar(x))) return [[head, ...v.map((x) => `- ${String(x)}`)].filter(Boolean).join("\n")];
    return v.flatMap((x, n) => render(x, `${label ?? ""}${label ? " " : ""}${n + 1}`));
  }
  const keys = Object.keys(v);
  return keys.flatMap((k) => render(v[k], label ? `${label} › ${k}` : keys.length === 1 ? null : k));
}

/** A task's report as markdown: a workflow's JSON return value unpacked into readable sections, a cut-off result
 *  ending in a note that names the full output file. */
export function taskReportMarkdown(result: string): string {
  const cut = TRUNCATED.exec(result);
  const body = cut ? result.slice(0, cut.index) : result;
  const note = cut ? [`*… ${cut[1]} more characters in \`${cut[2]}\`*`] : [];
  const t = body.trim();
  if (/^[{["]/.test(t)) {
    try {
      return [...render(parsePartialJson(t), null), ...note].join("\n\n");
    } catch {
      // Not JSON after all: fall through to reading it as markdown.
    }
  }
  return [body, ...note].join("\n\n");
}
