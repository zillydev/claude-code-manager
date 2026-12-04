/** Local image paths the agent writes in its replies, and where their bytes come from. */
import type { RenderedImage, RenderedTurn } from "../types";

const IMAGE_EXT = /\.(png|jpe?g|gif|webp|bmp|svg|avif|heic)$/i;
// Bare absolute or `~/` image paths in plain text; skips `//` URLs and `.ext.more` suffixes.
const TEXT_IMAGE_RE =
  /(?:^|[\s([{"'])((?:\/(?!\/)|~\/)[^\s"'`<>()[\]]+\.(?:png|jpe?g|gif|webp|bmp|svg|avif|heic))(?=$|[\s,;!?)\]}"']|\.(?!\w))/gi;
// claude-in-chrome's wording next to the screenshot it returns; the file itself is a temp that is soon deleted.
const SAVED_RE = /(?:^|\n)\s*Screenshot saved to:\s*(\S+)/g;

export function decode(p: string): string {
  try {
    return decodeURIComponent(p);
  } catch {
    return p;
  }
}

/** The local path a markdown image `src` names (absolute or `~/…`), or null
 *  for remote/data sources, non-images, and relative paths with no cwd. */
export function resolveImageSrc(src: string | undefined, cwd: string | null): string | null {
  if (!src) return null;
  let p = src.trim();
  if (p.startsWith("file://")) p = p.slice("file://".length);
  else if (/^[a-z][a-z0-9+.-]*:/i.test(p) || p.startsWith("//")) return null;
  p = decode(p);
  if (!IMAGE_EXT.test(p)) return null;
  if (p.startsWith("/") || p.startsWith("~/")) return p;
  if (!cwd) return null;
  return `${cwd.replace(/\/+$/, "")}/${p.replace(/^\.\//, "")}`;
}

/** An inline-code span that is an absolute or `~/` image path, trimmed. */
export function codeImagePath(text: string): string | null {
  const p = text.trim();
  if (p.includes("\n") || p.startsWith("//")) return null;
  if (!(p.startsWith("/") || p.startsWith("~/"))) return null;
  return IMAGE_EXT.test(p) ? p : null;
}

/** A `file://` link href naming an absolute or `~/` image path, decoded and without any `#fragment`. */
export function fileLinkImagePath(href: unknown): string | null {
  if (typeof href !== "string") return null;
  const trimmed = href.trim();
  if (!trimmed.startsWith("file://")) return null;
  const hash = trimmed.indexOf("#");
  const raw = trimmed.slice("file://".length, hash < 0 ? undefined : hash);
  return codeImagePath(decode(raw));
}

/** Bare absolute or `~/` image paths found inside a plain-text node. */
export function textImagePaths(text: string): string[] {
  const out: string[] = [];
  for (const m of text.matchAll(TEXT_IMAGE_RE)) {
    const p = m[1];
    if (p && !out.includes(p)) out.push(p);
  }
  return out;
}

/** The hast shape react-markdown hands its components. */
interface HastNode {
  type: string;
  tagName?: string;
  value?: string;
  properties?: { href?: unknown };
  children?: unknown[];
}

const BLOCK_TAGS = new Set(["p", "ul", "ol", "li", "pre", "blockquote", "table"]);

/** Image paths in a paragraph's or list item's own inline code, `file://` links, or plain text; nested blocks render their own. */
export function inlineImagePaths(node: unknown): string[] {
  const out: string[] = [];
  const add = (p: string | null) => {
    if (p && !out.includes(p)) out.push(p);
  };
  const walk = (n: HastNode, root: boolean) => {
    if (n.type === "text") {
      if (n.value) for (const p of textImagePaths(n.value)) add(p);
      return;
    }
    if (n.type !== "element" && n.type !== "root") return;
    if (!root && n.tagName && BLOCK_TAGS.has(n.tagName)) return;
    if (n.tagName === "code") {
      const text = (n.children ?? []).map((c) => (c as HastNode).value ?? "").join("");
      add(codeImagePath(text));
      return;
    }
    if (n.tagName === "a") {
      add(fileLinkImagePath(n.properties?.href));
      return;
    }
    for (const c of n.children ?? []) walk(c as HastNode, false);
  };
  if (node) walk(node as HastNode, true);
  return out;
}

/** Screenshots a tool returned, keyed by the path it said it saved them to.
 *  Paired by index, and only when the counts agree. */
export function savedImagePaths(turns: RenderedTurn[]): Map<string, RenderedImage> {
  const out = new Map<string, RenderedImage>();
  for (const turn of turns) {
    if (turn.type !== "assistant") continue;
    for (const b of turn.blocks) {
      if (b.type !== "tool_call" || !b.result?.images?.length) continue;
      const paths = [...b.result.text.matchAll(SAVED_RE)].map((m) => m[1]);
      if (paths.length !== b.result.images.length) continue;
      paths.forEach((p, i) => out.set(p, b.result!.images![i]));
    }
  }
  return out;
}

export type ImageLoader = (path: string) => Promise<RenderedImage>;

/** Reads through `read_image_file`, deduplicating concurrent reads of the same path without caching stale bytes
 *  across turns (an overwritten or newly created file is re-read when a later turn names it). */
export function makeImageLoader(
  invoke: (cmd: string, args: Record<string, unknown>) => Promise<RenderedImage>,
): ImageLoader {
  const inFlight = new Map<string, Promise<RenderedImage>>();
  return (path) => {
    let p = inFlight.get(path);
    if (!p) {
      p = invoke("read_image_file", { path }).finally(() => {
        if (inFlight.get(path) === p) inFlight.delete(path);
      });
      inFlight.set(path, p);
    }
    return p;
  };
}
