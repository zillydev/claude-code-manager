import { memo } from "react";
import Markdown from "react-markdown";
import { MD_REHYPE, MD_REMARK } from "./markdown";
import { MD_PATH_COMPONENTS, mdUrlTransform } from "./PathImage";
import { splitInsights } from "../lib/insights";

// An insight rendered as the terminal does; CSS border rules fill the width
// crisply where literal ─ characters would wrap.
function InsightBlock({ content }: { content: string }) {
  return (
    <div className="my-3">
      <div className="flex items-center gap-2 text-xs font-semibold text-[var(--color-accent)]">
        <span className="whitespace-nowrap">★ Insight</span>
        <span className="flex-1 border-t border-[var(--color-accent)] opacity-50" />
      </div>
      <div className="py-1">
        <Markdown remarkPlugins={MD_REMARK} rehypePlugins={MD_REHYPE} components={MD_PATH_COMPONENTS} urlTransform={mdUrlTransform}>{content}</Markdown>
      </div>
      <div className="border-t border-[var(--color-accent)] opacity-50" />
    </div>
  );
}

// Parsing is the most expensive part of a render: memoized on the text, a block is not
// re-parsed when the transcript re-renders for an unrelated reason (a find keystroke).
const MarkdownBlock = memo(function MarkdownBlock({ text }: { text: string }) {
  const segs = splitInsights(text);
  // Fast path: no insight block → one Markdown render (unchanged behavior).
  if (segs.length === 1 && segs[0].kind === "md") {
    return <Markdown remarkPlugins={MD_REMARK} rehypePlugins={MD_REHYPE} components={MD_PATH_COMPONENTS} urlTransform={mdUrlTransform}>{text}</Markdown>;
  }
  return (
    <>
      {segs.map((s, i) =>
        s.kind === "insight" ? (
          <InsightBlock key={i} content={s.content} />
        ) : (
          <Markdown key={i} remarkPlugins={MD_REMARK} rehypePlugins={MD_REHYPE} components={MD_PATH_COMPONENTS} urlTransform={mdUrlTransform}>
            {s.text}
          </Markdown>
        ),
      )}
    </>
  );
});

export default MarkdownBlock;
