/** How agy's `[name](file:///abs/path#L5-L9)` links read in its CLI: the path, then the lines. */
import { decode } from "./imagePaths";

/** `/Users/<name>/…` as `~/…`. */
export function shortenHome(p: string): string {
  return p.replace(/^\/Users\/[^/]+/, "~");
}

/** A `file://` URL as `path:5-9`, relative to `cwd` when inside it; null for any other URL. */
export function fileLinkLabel(href: string | undefined, cwd: string | null): string | null {
  if (!href?.startsWith("file://")) return null;
  const hash = href.indexOf("#");
  const path = decode(href.slice("file://".length, hash < 0 ? undefined : hash));
  const lines = hash < 0 ? null : /^L(\d+)(?:-L?(\d+))?$/.exec(href.slice(hash + 1));
  const root = cwd?.replace(/\/+$/, "");
  const shown = root && path.startsWith(`${root}/`) ? path.slice(root.length + 1) : shortenHome(path);
  if (!lines) return shown;
  return `${shown}:${lines[1]}${lines[2] ? `-${lines[2]}` : ""}`;
}
