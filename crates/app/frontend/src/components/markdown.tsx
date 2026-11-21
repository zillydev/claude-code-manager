import { memo } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkBreaks from "remark-breaks";
import rehypeHighlight from "rehype-highlight";
import { openUrl } from "@tauri-apps/plugin-opener";

// remark-breaks renders a single newline as a line break, the chat convention; strict CommonMark would glue
// "**3. Heading**\ntext" onto one line.
export const MD_REMARK = [remarkGfm, remarkBreaks];
// `detect` off: only explicitly tagged fences highlight, since auto-detection on tool output guesses wrong.
export const MD_REHYPE = [[rehypeHighlight, { detect: false }] as unknown as import("unified").Pluggable];

export function ExternalLink({ href, children }: { href?: string; children?: React.ReactNode }) {
  return (
    <a
      href={href}
      onClick={(e) => {
        e.preventDefault();
        if (href) openUrl(href).catch((err) => console.error("openUrl failed:", err));
      }}
    >
      {children}
    </a>
  );
}

// No path-image components: their text depends on what the disk holds, and `markdownText` must be pure.
const PLAIN_COMPONENTS = { a: ExternalLink };

/** Markdown whose rendered text is exactly `markdownText(text)`, so find can paint model-side offsets into it. */
export const PlainMarkdown = memo(function PlainMarkdown({ text }: { text: string }) {
  return (
    <Markdown remarkPlugins={MD_REMARK} rehypePlugins={MD_REHYPE} components={PLAIN_COMPONENTS}>
      {text}
    </Markdown>
  );
});

const ENTITIES: Record<string, string> = { "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#x27;": "'" };
const textCache = new Map<string, string>();
const CACHE_MAX = 200;

/** The `textContent` of `<PlainMarkdown text={text} />`, from the same render. */
export function markdownText(text: string): string {
  const hit = textCache.get(text);
  if (hit !== undefined) return hit;
  const html = renderToStaticMarkup(<PlainMarkdown text={text} />);
  const out = html.replace(/<[^>]*>/g, "").replace(/&(?:amp|lt|gt|quot|#x27);/g, (e) => ENTITIES[e]);
  if (textCache.size >= CACHE_MAX) textCache.delete(textCache.keys().next().value!);
  textCache.set(text, out);
  return out;
}
