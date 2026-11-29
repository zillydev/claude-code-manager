import { useMemo } from "react";
import { OutcomeRow } from "./OutcomeRow";
import MarkdownBlock from "./MarkdownBlock";
import BodyBox from "./BodyBox";
import { AnsiText } from "./AnsiText";
import { lineCount, SCROLL_PX, type AppearanceMode } from "../lib/appearance";

const ANSI = /\u001b\[/;

/** Whether a command's output draws anything: `/clear`'s is empty, and `/compact`'s "Compacted" is the divider's to say. */
export function outputDraws(command: string, text: string): boolean {
  const t = text.trim();
  return t !== "" && !(/^\/compact\b/.test(command) && t === "Compacted");
}

/** What a local command printed, under its command in Claude's column: Claude's markdown, or the TUI's coloured text in
 *  a box that scrolls. */
export default function CommandOutput({
  command,
  text,
  segId,
  mode,
  modeSeq,
}: {
  command: string;
  text: string;
  segId: string;
  mode: AppearanceMode;
  modeSeq: number;
}) {
  const ansi = ANSI.test(text);
  const lines = useMemo(() => (ansi && mode.shellOutput.kind === "clamp" ? lineCount(text) : 0), [ansi, mode.shellOutput.kind, text]);
  if (!outputDraws(command, text)) return null;
  return (
    <OutcomeRow data-chat-output className="mt-1">
      {ansi ? (
        <BodyBox height={mode.shellOutput} scrollPx={SCROLL_PX.shellOutput} lines={lines} modeSeq={modeSeq} fade="var(--color-bg)">
          {(style, ref) => (
            <pre ref={ref} data-seg-id={segId} className="overflow-x-auto whitespace-pre text-xs" style={style}>
              <AnsiText text={text} />
            </pre>
          )}
        </BodyBox>
      ) : (
        <div data-seg-id={segId} className="prose prose-sm chat-output-prose max-w-none overflow-x-auto">
          <MarkdownBlock text={text} />
        </div>
      )}
    </OutcomeRow>
  );
}
