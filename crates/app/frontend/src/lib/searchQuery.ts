import type { Provider } from "../types";
import { parseProvider } from "./provider";

/** Discord-style query: `key:value` operators (values may be quoted) + free text. */
export interface SearchQuery {
  text: string;
  project?: string;
  role?: "user" | "assistant";
  /** Epoch seconds (local; midnight for date-only). `after` inclusive, `before` exclusive. */
  after?: number;
  before?: number;
  tags: string[];
  bookmarked: boolean;
  tool?: string;
  hasLink: boolean;
  session?: string;
  /** Only sessions this CLI wrote. */
  provider?: Provider;
  /** Human-readable problems (e.g. a malformed date) — shown inline, never fatal. */
  errors: string[];
}

const KEYS = new Set(["in", "from", "before", "after", "tag", "is", "tool", "has", "session", "provider"]);

/** `yyyy-mm-dd` (local midnight) or `yyyy-mm-ddThh:mm` (local minute). */
function localDate(value: string): number | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})(?:T(\d{2}):(\d{2}))?$/.exec(value);
  if (!m) return null;
  const [y, mo, d, h, mi] = [m[1], m[2], m[3], m[4] ?? "0", m[5] ?? "0"].map(Number);
  // Date rolls an out-of-range field into the next one (month 13 → next year), so range-check first.
  const daysInMonth = new Date(y, mo, 0).getDate();
  if (mo < 1 || mo > 12 || d < 1 || d > daysInMonth || h > 23 || mi > 59) return null;
  return Math.floor(new Date(y, mo - 1, d, h, mi).getTime() / 1000);
}

/** Parse; unknown `foo:bar` stays literal text (Discord behaviour). */
export function parseSearchQuery(input: string): SearchQuery {
  const q: SearchQuery = { text: "", tags: [], bookmarked: false, hasLink: false, errors: [] };
  const free: string[] = [];
  const re = /(\w+):(?:"([^"]*)"|(\S+))|"([^"]*)"|(\S+)/g;
  for (const m of input.matchAll(re)) {
    const [, key, qv, bv, quoted, bare] = m;
    if (key !== undefined) {
      const val = qv ?? bv ?? "";
      const k = key.toLowerCase();
      if (!KEYS.has(k)) {
        free.push(m[0]);
        continue;
      }
      switch (k) {
        case "in": q.project = val; break;
        case "session": q.session = val; break;
        case "tool": q.tool = val; break;
        case "provider": {
          const p = parseProvider(val);
          if (p) q.provider = p;
          else q.errors.push(`provider: expects claude|agy, got "${val}"`);
          break;
        }
        case "tag": if (val) q.tags.push(val); break;
        case "from": {
          const v = val.toLowerCase();
          if (v === "user" || v === "assistant") q.role = v;
          else q.errors.push(`from: expects user|assistant, got "${val}"`);
          break;
        }
        case "is":
          if (val.toLowerCase() === "bookmarked") q.bookmarked = true;
          else q.errors.push(`is: expects bookmarked, got "${val}"`);
          break;
        case "has":
          if (val.toLowerCase() === "link") q.hasLink = true;
          else q.errors.push(`has: expects link, got "${val}"`);
          break;
        case "before":
        case "after": {
          const ts = localDate(val);
          if (ts === null) q.errors.push(`${k}: expects yyyy-mm-dd or yyyy-mm-ddThh:mm, got "${val}"`);
          else if (k === "after") q.after = ts;
          else q.before = ts;
          break;
        }
      }
    } else {
      free.push(quoted ?? bare ?? "");
    }
  }
  q.text = free.join(" ").trim();
  return q;
}

/** Whether the query narrows anything at all — an empty query must not trigger
 *  a whole-disk walk. */
export function isRunnable(q: SearchQuery): boolean {
  return (
    q.text.length > 0 || q.bookmarked || q.hasLink ||
    !!(q.project || q.role || q.tool || q.session || q.provider || q.after || q.before || q.tags.length)
  );
}
